use anyhow::Result;
use elf;

pub fn load_kernel (
    guest_mem: *mut libc::c_void,
    kernel_path: &str,
) -> Result<u64>{
    
    
    let kernel_bytes = std::fs::read(kernel_path)?;

    println!("Kernel size: {} bytes", kernel_bytes.len());

    let elf = elf::ElfBytes::<elf::endian::AnyEndian>::minimal_parse(&kernel_bytes)?;

    // we point rip to entrypoint
    let entrypoint = elf.ehdr.e_entry;
    println!("Entrypoint: {:#x}", entrypoint);

    // load segments into guest memory
    let segments = elf.segments().ok_or(anyhow::anyhow!("no segments"))?;
    
    for segment in segments {
        if segment.p_type == elf::abi::PT_LOAD {
            let offset = segment.p_offset as usize;
            let size = segment.p_filesz as usize;
            let dest = segment.p_paddr as usize;
            
            let mem_size = segment.p_memsz as usize;

            unsafe {
                // Copy the file-backed portion
                std::ptr::copy_nonoverlapping(
                    kernel_bytes[offset..].as_ptr(),
                    (guest_mem as *mut u8).add(dest),
                    size
                );

                // Zero the BSS portion (memsz - filesz)
                if mem_size > size {
                    std::ptr::write_bytes(
                        (guest_mem as *mut u8).add(dest + size),
                        0,
                        mem_size - size,
                    );
                }
            }
            println!("Loaded segment at {:#x}, size {} (memsz {})", dest, size, mem_size);
        }
    }
    Ok(entrypoint)

}
