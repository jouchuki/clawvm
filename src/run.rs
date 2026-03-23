use kvm_ioctls::{VcpuExit, VcpuFd};
use anyhow::Result;
use std::io::Write;

pub fn run_vcpu(vcpu: &mut VcpuFd) -> Result<()> {
    let mut pit_counter: u16 = 0xFFFF;
    let mut pit_gate: bool = false;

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
                        // Serial port — print character
                        let ch = data[0] as char;
                        print!("{}", ch);
                        if ch == '\n' {
                            std::io::stdout().flush().ok();
                        }
                    }
                    0x42 => {
                        // PIT channel 2 data — load counter
                        pit_counter = 0xFFFF;
                    }
                    _ => {}
                }
            }
            VcpuExit::IoIn(port, data) => {
                match port {
                    0x42 => {
                        // PIT channel 2 — return decrementing counter byte
                        data[0] = (pit_counter & 0xFF) as u8;
                        pit_counter = pit_counter.wrapping_sub(0x100);
                    }
                    0x61 => {
                        // PIT gate — toggle bit 5 (OUT2) to signal counter rollover
                        pit_gate = !pit_gate;
                        data[0] = if pit_gate { 0x20 } else { 0x00 };
                    }
                    0x3fd => {
                        // Serial line status: TX ready + TX empty
                        data[0] = 0x60;
                    }
                    _ => {
                        data[0] = 0;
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
