pub const BOOT_PARAMS_ADDR: u64 = 0x7000;
const CMDLINE_ADDR: u64 = 0x20000;
const CMDLINE: &str = "console=ttyS0 earlyprintk=serial reboot=k panic=1 pci=off \
                       lpj=1000000 \
                       virtio_mmio.device=512@0xd0000000:5 root=/dev/vda rw \
                       init=/bin/sh\0";
                       
// Page table addresses in guest physical memory
pub const PML4_ADDR: u64 = 0x9000;
const PDPT_LOW: u64 = 0xA000;
const PD_LOW: u64 = 0xB000;
const PDPT_HIGH: u64 = 0xC000;
const PD_HIGH: u64 = 0xD000;

// GDT address in guest physical memory
pub const GDT_ADDR: u64 = 0xE000;


pub fn setup_boot_params(
    guest_mem: *mut libc::c_void,
    mem_size: u64
) -> anyhow::Result<()> {
    unsafe {
        std::ptr::write_bytes(
            (guest_mem as *mut u8).add(BOOT_PARAMS_ADDR as usize),
            0,
            4096, // kb
        );

    // cls write into guest memory
    let cmdline_ptr = (guest_mem as *mut u8).add(CMDLINE_ADDR as usize);
    std::ptr::copy_nonoverlapping(
        CMDLINE.as_ptr(),
        cmdline_ptr,
        CMDLINE.len()
    );

    let bp = (guest_mem as *mut u8).add(BOOT_PARAMS_ADDR as usize);

    // magic number to tell kernel both numbers are valid
    *(bp.add(0x1fe) as *mut u16) = 0xaa55;

    // boot protocol version (2.14)
    *(bp.add(0x206) as *mut u16) = 0x020e;

    // type of loader — unknown loader
    *(bp.add(0x210) as *mut u8) = 0xff;

    // loadflags: LOADED_HIGH (bit 0) + CAN_USE_HEAP (bit 7)
    *(bp.add(0x211) as *mut u8) = 0x01 | 0x80;

    // command line pointer
    *(bp.add(0x228) as *mut u32) = CMDLINE_ADDR as u32;

    // e820 memory map
    // e820 map count at offset 0x1e8
    *(bp.add(0x1e8) as *mut u8) = 3;

    // Each e820 entry is 20 bytes: addr(u64) + size(u64) + type(u32)
    // Must use write_unaligned since entries aren't 8-byte aligned
    let e820 = bp.add(0x2d0);

    // Entry 0: conventional memory (0 to 640K)
    std::ptr::write_unaligned(e820 as *mut u64, 0x0u64);
    std::ptr::write_unaligned(e820.add(8) as *mut u64, 0xA0000u64);
    std::ptr::write_unaligned(e820.add(16) as *mut u32, 1u32);

    // Entry 1: reserved (640K to 1M — ISA hole)
    let e1 = e820.add(20);
    std::ptr::write_unaligned(e1 as *mut u64, 0xA0000u64);
    std::ptr::write_unaligned(e1.add(8) as *mut u64, 0x60000u64);
    std::ptr::write_unaligned(e1.add(16) as *mut u32, 2u32);

    // Entry 2: usable RAM (1M to end of memory)
    let e2 = e820.add(40);
    std::ptr::write_unaligned(e2 as *mut u64, 0x100000u64);
    std::ptr::write_unaligned(e2.add(8) as *mut u64, mem_size - 0x100000);
    std::ptr::write_unaligned(e2.add(16) as *mut u32, 1u32);
    }
    
    unsafe {
    let bp = (guest_mem as *mut u8).add(BOOT_PARAMS_ADDR as usize);
    let magic = *(bp.add(0x1fe) as *mut u16);
    let loader = *(bp.add(0x210) as *mut u8);
    let cmdline = *(bp.add(0x228) as *mut u32);
    println!("boot_params: magic={:#x} loader={:#x} cmdline={:#x}", 
             magic, loader, cmdline);
}
    Ok(())
}

pub fn setup_gdt(guest_mem: *mut libc::c_void) -> anyhow::Result<()> {
    unsafe {
        let gdt = (guest_mem as *mut u8).add(GDT_ADDR as usize) as *mut u64;

        // GDT entry 0: null descriptor (required)
        *gdt = 0;

        // GDT entry 1 (selector 0x08): 64-bit code segment
        // Base=0, Limit=0xFFFFF, Type=0xA (execute/read), S=1, DPL=0, P=1, L=1, G=1
        *gdt.add(1) = 0x00AF_9A00_0000_FFFF;

        // GDT entry 2 (selector 0x10): 64-bit data segment
        // Base=0, Limit=0xFFFFF, Type=0x2 (read/write), S=1, DPL=0, P=1, G=1
        *gdt.add(2) = 0x00CF_9200_0000_FFFF;
    }
    Ok(())
}

pub fn setup_page_tables(guest_mem: *mut libc::c_void) -> anyhow::Result<()> {
    unsafe {
        // Zero out the 5 pages we'll use for page tables
        std::ptr::write_bytes(
            (guest_mem as *mut u8).add(PML4_ADDR as usize),
            0,
            5 * 4096,
        );

        let pml4 = (guest_mem as *mut u8).add(PML4_ADDR as usize) as *mut u64;
        let pdpt_low = (guest_mem as *mut u8).add(PDPT_LOW as usize) as *mut u64;
        let pd_low = (guest_mem as *mut u8).add(PD_LOW as usize) as *mut u64;
        let pdpt_high = (guest_mem as *mut u8).add(PDPT_HIGH as usize) as *mut u64;
        let pd_high = (guest_mem as *mut u8).add(PD_HIGH as usize) as *mut u64;

        // Identity map: PML4[0] -> PDPT_LOW -> PD_LOW
        // Maps virtual 0x0..0x8000000 to physical 0x0..0x8000000
        *pml4 = PDPT_LOW | 0x3;
        *pdpt_low = PD_LOW | 0x3;
        for i in 0..64u64 {
            *pd_low.add(i as usize) = (i * 0x200000) | 0x83;
        }

        // Kernel map: PML4[511] -> PDPT_HIGH -> PD_HIGH
        // Maps virtual 0xffffffff80000000..0xffffffff88000000
        // to physical 0x0..0x8000000
        // PML4 index for 0xffffffff81000000 is 511
        *pml4.add(511) = PDPT_HIGH | 0x3;
        // PDPT index for 0xffffffff81000000 is 510
        *pdpt_high.add(510) = PD_HIGH | 0x3;
        for i in 0..64u64 {
            *pd_high.add(i as usize) = (i * 0x200000) | 0x83;
        }
    }
    Ok(())
}