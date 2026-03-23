use kvm_ioctls::{VcpuExit, VcpuFd, VmFd};
use anyhow::Result;
use std::io::Write;

use crate::virtio_blk::{self, VirtioBlk, VIRTIO_MMIO_BASE, VIRTIO_MMIO_SIZE, VIRTIO_IRQ};

pub fn run_vcpu(
    vcpu: &mut VcpuFd,
    vm: &VmFd,
    guest_mem: *mut libc::c_void,
    mut blk: VirtioBlk,
) -> Result<()> {
    let mut pit_counter: u16 = 0xFFFF;
    let mut pit_gate: bool = false;
    let mem = guest_mem as *mut u8;

    loop {
        let exit = vcpu.run()?;
        match exit {
            VcpuExit::Hlt => {
                let regs = vcpu.get_regs()?;
                println!("\nGuest halted at rip={:#x}", regs.rip);
                break;
            }
            VcpuExit::IoOut(port, data) => {
                match port {
                    0x3f8 => {
                        let ch = data[0] as char;
                        print!("{}", ch);
                        if ch == '\n' {
                            std::io::stdout().flush().ok();
                        }
                    }
                    0x42 => {
                        pit_counter = 0xFFFF;
                    }
                    _ => {}
                }
            }
            VcpuExit::IoIn(port, data) => {
                match port {
                    0x42 => {
                        data[0] = (pit_counter & 0xFF) as u8;
                        pit_counter = pit_counter.wrapping_sub(0x100);
                    }
                    0x61 => {
                        pit_gate = !pit_gate;
                        data[0] = if pit_gate { 0x20 } else { 0x00 };
                    }
                    0x3fd => {
                        data[0] = 0x60;
                    }
                    _ => {
                        data[0] = 0;
                    }
                }
            }
            VcpuExit::MmioRead(addr, data) => {
                if addr >= VIRTIO_MMIO_BASE && addr < VIRTIO_MMIO_BASE + VIRTIO_MMIO_SIZE {
                    blk.mmio_read(addr - VIRTIO_MMIO_BASE, data);
                }
            }
            VcpuExit::MmioWrite(addr, data) => {
                if addr >= VIRTIO_MMIO_BASE && addr < VIRTIO_MMIO_BASE + VIRTIO_MMIO_SIZE {
                    let offset = addr - VIRTIO_MMIO_BASE;
                    blk.mmio_write(offset, data);

                    // If guest wrote to QueueNotify, process pending IO
                    if offset == 0x050 {
                        blk.process_queue(mem);
                        // Inject interrupt to notify guest of completion
                        if blk.has_interrupt() {
                            vm.set_irq_line(VIRTIO_IRQ, true)?;
                            vm.set_irq_line(VIRTIO_IRQ, false)?;
                        }
                    }
                }
            }
            VcpuExit::Shutdown => {
                let regs = vcpu.get_regs()?;
                let sregs = vcpu.get_sregs()?;
                println!("\nSHUTDOWN (triple fault):");
                println!("  rip={:#x} rsp={:#x}", regs.rip, regs.rsp);
                println!("  cr0={:#x} cr3={:#x} cr4={:#x} efer={:#x}",
                     sregs.cr0, sregs.cr3, sregs.cr4, sregs.efer);
                break;
            }
            VcpuExit::InternalError => {
                println!("KVM internal error");
                break;
            }
            _ => {}
        }
    }
    Ok(())
}
