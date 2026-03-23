use kvm_bindings::kvm_userspace_memory_region;
use kvm_ioctls;
use anyhow::{Ok, Result};
use libc;


pub const MEM_SIZE: usize = 4096 * 1024 * 1024; // 128 bytes * 1024 for kb * 1024 for mb


pub fn setup_memory(vm: &kvm_ioctls::VmFd) -> Result<*mut libc::c_void> {

    let guest_mem = unsafe {
            libc::mmap(
                std::ptr::null_mut(), // put onto any random address in memory
                MEM_SIZE, // size of memory to allocate
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANONYMOUS | libc:: MAP_SHARED | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };

        // MAP_ANONYMOUS — not backed by a file. Just raw RAM. The -1 fd and 0 offset 
        // are required dummies when you use this — there's no file to reference.
        // MAP_SHARED — changes are visible to other processes that map the same region. 
        // You need this because KVM (kernel) and your VMM process both need to see the same physical pages. 
        // If you used MAP_PRIVATE, the kernel's writes wouldn't be visible to you.
        // MAP_NORESERVE — don't reserve swap space upfront. 
        // The 128MB isn't actually allocated until pages are touched. Saves real memory during boot when most of guest RAM is unused.

        // fd = -1, offset = 0 — mmap can also map files into memory: open a file, pass its fd, and the file's bytes appear at that address. 
        // That's how executables are loaded. Here we don't want a file — just anonymous RAM — so fd is -1 (no file) and offset is 0 (meaningless, ignored).


        if guest_mem == libc::MAP_FAILED {
            anyhow::bail!("mmap failed"); // create an error and return
        } else {
            println!("512 Mb RAM allocated at: {:?}", guest_mem);
        }

        let mem_region = kvm_userspace_memory_region {
            slot: 0,
            guest_phys_addr: 0x0,
            memory_size: MEM_SIZE as u64,
            userspace_addr: guest_mem as u64,
            flags: 0,
        };

        unsafe { vm.set_user_memory_region(mem_region)?; }
        println!("Guest memory registered with KVM");
        Ok(guest_mem)
        
    }