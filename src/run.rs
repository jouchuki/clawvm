use kvm_ioctls::{VcpuExit, VcpuFd, VmFd};
use anyhow::Result;
use std::io::Write;

use crate::virtio_blk::{VirtioBlk, VIRTIO_MMIO_BASE, VIRTIO_MMIO_SIZE, VIRTIO_IRQ};

const SERIAL_IRQ: u32 = 4; // COM1 IRQ

fn set_raw_mode() -> libc::termios {
    let mut orig: libc::termios = unsafe { std::mem::zeroed() };
    unsafe { libc::tcgetattr(0, &mut orig) };
    let mut raw = orig;
    unsafe { libc::cfmakeraw(&mut raw) };
    unsafe { libc::tcsetattr(0, libc::TCSANOW, &raw) };
    let flags = unsafe { libc::fcntl(0, libc::F_GETFL) };
    unsafe { libc::fcntl(0, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    orig
}

fn restore_mode(orig: &libc::termios) {
    unsafe { libc::tcsetattr(0, libc::TCSANOW, orig) };
    let flags = unsafe { libc::fcntl(0, libc::F_GETFL) };
    unsafe { libc::fcntl(0, libc::F_SETFL, flags & !libc::O_NONBLOCK) };
}

fn try_read_stdin() -> Option<u8> {
    let mut buf = [0u8; 1];
    let n = unsafe { libc::read(0, buf.as_mut_ptr() as *mut libc::c_void, 1) };
    if n == 1 { Some(buf[0]) } else { None }
}

pub fn run_vcpu(
    vcpu: &mut VcpuFd,
    vm: &VmFd,
    guest_mem: *mut libc::c_void,
    mut blk: VirtioBlk,
) -> Result<()> {
    let mem = guest_mem as *mut u8;
    let mut pending_input: Option<u8> = None;
    let mut thre_pending: bool = false;

    // UART register state for 8250 driver probe
    let mut uart_ier: u8 = 0;   // 0x3F9: Interrupt Enable Register
    let mut uart_lcr: u8 = 0;   // 0x3FB: Line Control Register
    let mut uart_mcr: u8 = 0;   // 0x3FC: Modem Control Register
    let mut uart_scr: u8 = 0;   // 0x3F7: Scratch Register

    let orig_termios = set_raw_mode();

    let result = (|| -> Result<()> {
        loop {
            // Check for stdin data and inject serial IRQ
            if pending_input.is_none() {
                pending_input = try_read_stdin();
                if pending_input.is_some() {
                    vm.set_irq_line(SERIAL_IRQ, true)?;
                    vm.set_irq_line(SERIAL_IRQ, false)?;
                }
            }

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
                            thre_pending = true;
                            vm.set_irq_line(SERIAL_IRQ, true).ok();
                            vm.set_irq_line(SERIAL_IRQ, false).ok();
                        }
                        0x3f9 => { uart_ier = data[0]; }
                        0x3fb => { uart_lcr = data[0]; }
                        0x3fc => { uart_mcr = data[0]; }
                        0x3f7 => { uart_scr = data[0]; }
                        _ => {}
                    }
                }
                VcpuExit::IoIn(port, data) => {
                    match port {
                        0x3f8 => {
                            data[0] = pending_input.take().unwrap_or(0);
                        }
                        0x3f9 => { data[0] = uart_ier; }
                        0x3fa => {
                            // IIR: bits 7:6 = FIFO status (0xC0 = FIFOs enabled)
                            if pending_input.is_some() {
                                data[0] = 0xC4; // FIFOs + received data available
                            } else if thre_pending {
                                thre_pending = false;
                                data[0] = 0xC2; // FIFOs + THRE
                            } else {
                                data[0] = 0xC1; // FIFOs + no interrupt pending
                            }
                        }
                        0x3fb => { data[0] = uart_lcr; }
                        0x3fc => { data[0] = uart_mcr; }
                        0x3fd => {
                            // Line Status Register
                            if pending_input.is_none() {
                                pending_input = try_read_stdin();
                            }
                            let dr = if pending_input.is_some() { 1 } else { 0 };
                            data[0] = 0x60 | dr; // THRE + TEMT + DR
                        }
                        0x3fe => {
                            // Modem Status Register: CTS + DSR + DCD set
                            data[0] = 0xb0;
                        }
                        0x3f7 => { data[0] = uart_scr; }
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

                        if offset == 0x050 {
                            blk.process_queue(mem);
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
    })();

    restore_mode(&orig_termios);
    result
}
