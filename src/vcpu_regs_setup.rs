use kvm_ioctls;
use kvm_bindings::{kvm_regs, kvm_segment};
use anyhow::Result;

use crate::boot::{PML4_ADDR, GDT_ADDR};

const BOOT_PARAMS_ADDR: u64 = 0x7000;

fn code_segment() -> kvm_segment {
    kvm_segment {
        base: 0,
        limit: 0xFFFFFFFF,
        selector: 0x8,
        type_: 0xb,    // execute/read, accessed
        present: 1,
        dpl: 0,        // ring 0
        db: 0,         // must be 0 when l=1
        s: 1,          // code/data segment
        l: 1,          // long mode (64-bit)
        g: 1,          // 4KB granularity
        avl: 0,
        unusable: 0,
        padding: 0,
    }
}

fn data_segment() -> kvm_segment {
    kvm_segment {
        base: 0,
        limit: 0xFFFFFFFF,
        selector: 0x10,
        type_: 0x3,    // read/write, accessed
        present: 1,
        dpl: 0,
        db: 1,
        s: 1,
        l: 0,
        g: 1,
        avl: 0,
        unusable: 0,
        padding: 0,
    }
}

pub fn setup_registers(vcpu: &kvm_ioctls::VcpuFd, kernel_entrypoint: u64) -> Result<()> {
    let mut sregs = vcpu.get_sregs()?;

    // Point CR3 at the PML4 page table
    sregs.cr3 = PML4_ADDR;

    // CR4: enable PAE (bit 5) — required for long mode
    sregs.cr4 = 1 << 5;

    // CR0: PE(0) + MP(1) + ET(4) + NE(5) + WP(16) + AM(18) + PG(31)
    sregs.cr0 = (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5)
              | (1 << 16) | (1 << 18) | (1 << 31);

    // EFER: long mode enable (bit 8) + long mode active (bit 10)
    sregs.efer = (1 << 8) | (1 << 10);

    // GDT register — tells CPU where the GDT lives and how big it is
    sregs.gdt.base = GDT_ADDR;
    sregs.gdt.limit = 23; // 3 entries * 8 bytes - 1

    // Segment registers
    sregs.cs = code_segment();
    sregs.ds = data_segment();
    sregs.es = data_segment();
    sregs.ss = data_segment();

    vcpu.set_sregs(&sregs)?;

    let regs = kvm_regs {
        rip: kernel_entrypoint,
        rsi: BOOT_PARAMS_ADDR,
        rflags: 0x2,
        rsp: 0x80000,
        rbp: 0x80000,
        ..Default::default()
    };
    vcpu.set_regs(&regs)?;

    println!("registers set");
    Ok(())
}
