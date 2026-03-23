use kvm_ioctls::Kvm;
use anyhow::Result;

use crate::memory_alloc::MEM_SIZE;

mod memory_alloc;
mod vcpu_regs_setup;
mod run;
mod kernel;
mod boot;
mod virtio_blk;

const KERNEL_PATH: &str = "/home/jouchuki2/hobby/observeclaw-platform/observeclaw-vm/vmlinux";
const ROOTFS_PATH: &str = "/home/jouchuki2/hobby/observeclaw-platform/observeclaw-vm/rootfs.ext4";

fn main() -> Result<()> {
    let kvm = Kvm::new()?;
    println!("KVM opened. API version: {}", kvm.get_api_version());
    let vm = kvm.create_vm()?;
    println!("VM created.");

    // Create irqchip + PIT (must be before vCPU creation)
    vm.create_irq_chip()?;
    vm.create_pit2(kvm_bindings::kvm_pit_config::default())?;
    println!("IRQ chip + PIT created.");

    let mut vcpu = vm.create_vcpu(0)?;
    println!("vCPU created.");

    // Configure CPUID
    let supported_cpuid = kvm.get_supported_cpuid(kvm_bindings::KVM_MAX_CPUID_ENTRIES)?;
    vcpu.set_cpuid2(&supported_cpuid)?;
    println!("CPUID configured.");

    let guest_mem = memory_alloc::setup_memory(&vm)?;

    let entrypoint = kernel::load_kernel(guest_mem, KERNEL_PATH)?;

    boot::setup_boot_params(guest_mem, MEM_SIZE as u64)?;
    boot::setup_page_tables(guest_mem)?;
    boot::setup_gdt(guest_mem)?;

    vcpu_regs_setup::setup_registers(&vcpu, entrypoint)?;

    let blk = virtio_blk::VirtioBlk::new(ROOTFS_PATH)?;

    run::run_vcpu(&mut vcpu, &vm, guest_mem, blk)?;

    Ok(())
}
