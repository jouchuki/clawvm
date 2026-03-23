use kvm_ioctls::Kvm;
use anyhow::{Result};

use crate::memory_alloc::MEM_SIZE;

mod memory_alloc;
mod vcpu_regs_setup;
mod run;
mod kernel;
mod boot;

const KERNEL_PATH: &str = "/home/jouchuki2/hobby/observeclaw-platform/observeclaw-vm/vmlinux";

fn main() -> Result<()> {
    let kvm = Kvm::new()?;
    println!("KVM opened. API version: {}", kvm.get_api_version());
    let vm = kvm.create_vm()?;
    println!("VM created.");
    let mut vcpu= vm.create_vcpu(0)?;
    println!("vCPU created.");

    // Configure CPUID — tell the vCPU what features the host CPU supports
    let supported_cpuid = kvm.get_supported_cpuid(kvm_bindings::KVM_MAX_CPUID_ENTRIES)?;
    vcpu.set_cpuid2(&supported_cpuid)?;
    println!("CPUID configured.");

    let guest_mem = memory_alloc::setup_memory(&vm)?;

    let entrypoint = kernel::load_kernel(guest_mem, KERNEL_PATH)?;

    boot::setup_boot_params(guest_mem, MEM_SIZE as u64)?;
    boot::setup_page_tables(guest_mem)?;
    boot::setup_gdt(guest_mem)?;

    vcpu_regs_setup::setup_registers(&vcpu, entrypoint)?;

    run::run_vcpu(&mut vcpu)?;

    Ok(())
}
