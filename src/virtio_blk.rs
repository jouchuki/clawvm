use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use anyhow::Result;

// Virtio MMIO register offsets
const MAGIC_VALUE: u64 = 0x000;
const VERSION: u64 = 0x004;
const DEVICE_ID: u64 = 0x008;
const VENDOR_ID: u64 = 0x00C;
const DEVICE_FEATURES: u64 = 0x010;
const DEVICE_FEATURES_SEL: u64 = 0x014;
const DRIVER_FEATURES: u64 = 0x020;
const DRIVER_FEATURES_SEL: u64 = 0x024;
const QUEUE_SEL: u64 = 0x030;
const QUEUE_NUM_MAX: u64 = 0x034;
const QUEUE_NUM: u64 = 0x038;
const QUEUE_READY: u64 = 0x044;
const QUEUE_NOTIFY: u64 = 0x050;
const INTERRUPT_STATUS: u64 = 0x060;
const INTERRUPT_ACK: u64 = 0x064;
const STATUS: u64 = 0x070;
const QUEUE_DESC_LOW: u64 = 0x080;
const QUEUE_DESC_HIGH: u64 = 0x084;
const QUEUE_DRIVER_LOW: u64 = 0x090;
const QUEUE_DRIVER_HIGH: u64 = 0x094;
const QUEUE_DEVICE_LOW: u64 = 0x0A0;
const QUEUE_DEVICE_HIGH: u64 = 0x0A4;
const CONFIG: u64 = 0x100;

// Virtio block request types
const VIRTIO_BLK_T_IN: u32 = 0;  // read
const VIRTIO_BLK_T_OUT: u32 = 1; // write

// Virtio descriptor flags
const VRING_DESC_F_NEXT: u16 = 1;
// const VRING_DESC_F_WRITE: u16 = 2;

// MMIO base address — must not overlap with guest RAM (128MB = 0x8000000)
pub const VIRTIO_MMIO_BASE: u64 = 0xD0000000;
pub const VIRTIO_MMIO_SIZE: u64 = 0x200;
pub const VIRTIO_IRQ: u32 = 5;

const QUEUE_MAX_SIZE: u16 = 256;

pub struct VirtioBlk {
    disk: File,
    disk_size: u64, // in bytes

    // Device state
    status: u32,
    device_features_sel: u32,
    driver_features: u64,
    driver_features_sel: u32,
    interrupt_status: u32,

    // Queue state
    queue_sel: u32,
    queue_num: u16,
    queue_ready: bool,
    queue_desc: u64,   // physical address of descriptor table
    queue_driver: u64, // physical address of available ring
    queue_device: u64, // physical address of used ring

    // Tracking where we are in the available ring
    last_avail_idx: u16,
}

impl VirtioBlk {
    pub fn new(path: &str) -> Result<Self> {
        let disk = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?;
        let disk_size = disk.metadata()?.len();
        println!("VirtioBlk: opened {} ({} bytes, {} sectors)",
                 path, disk_size, disk_size / 512);
        Ok(Self {
            disk,
            disk_size,
            status: 0,
            device_features_sel: 0,
            driver_features: 0,
            driver_features_sel: 0,
            interrupt_status: 0,
            queue_sel: 0,
            queue_num: 0,
            queue_ready: false,
            queue_desc: 0,
            queue_driver: 0,
            queue_device: 0,
            last_avail_idx: 0,
        })
    }

    pub fn mmio_read(&self, offset: u64, data: &mut [u8]) {
        let val: u32 = match offset {
            MAGIC_VALUE => 0x74726976,   // "virt"
            VERSION => 2,                // virtio 1.0 (modern)
            DEVICE_ID => 2,              // block device
            VENDOR_ID => 0x554D4551,     // "QEMU"
            DEVICE_FEATURES => {
                if self.device_features_sel == 0 {
                    // Feature bit 0: (none needed for basic operation)
                    0
                } else if self.device_features_sel == 1 {
                    // Bit 32: VIRTIO_F_VERSION_1
                    1 << 0
                } else {
                    0
                }
            }
            QUEUE_NUM_MAX => QUEUE_MAX_SIZE as u32,
            QUEUE_READY => self.queue_ready as u32,
            INTERRUPT_STATUS => self.interrupt_status,
            STATUS => self.status,
            CONFIG => {
                // Capacity in sectors (low 32 bits)
                (self.disk_size / 512) as u32
            }
            0x104 => {
                // Capacity high 32 bits
                ((self.disk_size / 512) >> 32) as u32
            }
            _ => 0,
        };

        let bytes = val.to_le_bytes();
        let len = data.len().min(4);
        data[..len].copy_from_slice(&bytes[..len]);
    }

    pub fn mmio_write(&mut self, offset: u64, data: &[u8]) {
        let val = match data.len() {
            4 => u32::from_le_bytes(data.try_into().unwrap()),
            2 => u16::from_le_bytes(data.try_into().unwrap()) as u32,
            1 => data[0] as u32,
            _ => return,
        };

        match offset {
            DEVICE_FEATURES_SEL => self.device_features_sel = val,
            DRIVER_FEATURES_SEL => self.driver_features_sel = val,
            DRIVER_FEATURES => {
                if self.driver_features_sel == 0 {
                    self.driver_features = (self.driver_features & 0xFFFFFFFF00000000) | val as u64;
                } else {
                    self.driver_features = (self.driver_features & 0xFFFFFFFF) | ((val as u64) << 32);
                }
            }
            STATUS => {
                self.status = val;
                if val == 0 {
                    // Device reset
                    self.queue_ready = false;
                    self.queue_num = 0;
                    self.last_avail_idx = 0;
                    self.interrupt_status = 0;
                }
            }
            QUEUE_SEL => self.queue_sel = val,
            QUEUE_NUM => self.queue_num = val as u16,
            QUEUE_READY => self.queue_ready = val == 1,
            QUEUE_DESC_LOW => self.queue_desc = (self.queue_desc & 0xFFFFFFFF00000000) | val as u64,
            QUEUE_DESC_HIGH => self.queue_desc = (self.queue_desc & 0xFFFFFFFF) | ((val as u64) << 32),
            QUEUE_DRIVER_LOW => self.queue_driver = (self.queue_driver & 0xFFFFFFFF00000000) | val as u64,
            QUEUE_DRIVER_HIGH => self.queue_driver = (self.queue_driver & 0xFFFFFFFF) | ((val as u64) << 32),
            QUEUE_DEVICE_LOW => self.queue_device = (self.queue_device & 0xFFFFFFFF00000000) | val as u64,
            QUEUE_DEVICE_HIGH => self.queue_device = (self.queue_device & 0xFFFFFFFF) | ((val as u64) << 32),
            QUEUE_NOTIFY => {
                // Guest says "I put a request in the queue"
                // We handle it inline — no async needed
            }
            INTERRUPT_ACK => {
                self.interrupt_status &= !val;
            }
            _ => {}
        }
    }

    pub fn has_interrupt(&self) -> bool {
        self.interrupt_status != 0
    }

    /// Process all pending requests in the virtqueue.
    /// Called when we get a QueueNotify write.
    pub fn process_queue(&mut self, guest_mem: *mut u8) {
        if !self.queue_ready || self.queue_desc == 0 {
            return;
        }

        loop {
            // Read available ring: { flags(u16), idx(u16), ring[](u16) }
            let avail_idx = read_u16(guest_mem, self.queue_driver + 2);

            if self.last_avail_idx == avail_idx {
                break; // No new requests
            }

            // Get descriptor chain head index from the available ring
            let ring_idx = (self.last_avail_idx % self.queue_num) as u64;
            let desc_idx = read_u16(guest_mem, self.queue_driver + 4 + ring_idx * 2);

            self.process_request(guest_mem, desc_idx);

            // Write to used ring: { flags(u16), idx(u16), ring[]({id(u32), len(u32)}) }
            let used_idx = read_u16(guest_mem, self.queue_device + 2);
            let used_ring_idx = (used_idx % self.queue_num) as u64;
            // Each used ring entry is 8 bytes: id(u32) + len(u32)
            write_u32(guest_mem, self.queue_device + 4 + used_ring_idx * 8, desc_idx as u32);
            write_u32(guest_mem, self.queue_device + 4 + used_ring_idx * 8 + 4, 0);
            // Increment used idx
            write_u16(guest_mem, self.queue_device + 2, used_idx.wrapping_add(1));

            self.last_avail_idx = self.last_avail_idx.wrapping_add(1);
            self.interrupt_status |= 1; // Used buffer notification
        }
    }

    fn process_request(&mut self, guest_mem: *mut u8, head: u16) {
        // Walk the descriptor chain:
        // desc 0: virtio_blk_outhdr { type(u32), reserved(u32), sector(u64) } — 16 bytes, read-only
        // desc 1: data buffer — read or write depending on request type
        // desc 2: status byte — device-writable (1 byte)

        let mut idx = head;

        // Descriptor 0: request header
        let (hdr_addr, _, hdr_flags, hdr_next) = read_desc(guest_mem, self.queue_desc, idx);
        let req_type = read_u32(guest_mem, hdr_addr);
        let sector = read_u64(guest_mem, hdr_addr + 8);

        if hdr_flags & VRING_DESC_F_NEXT == 0 {
            return; // Malformed
        }
        idx = hdr_next;

        // Descriptor 1: data buffer
        let (data_addr, data_len, data_flags, data_next) = read_desc(guest_mem, self.queue_desc, idx);

        let status: u8 = match req_type {
            VIRTIO_BLK_T_IN => {
                // Read from disk into guest memory
                let offset = sector * 512;
                if self.disk.seek(SeekFrom::Start(offset)).is_ok() {
                    let buf = unsafe {
                        std::slice::from_raw_parts_mut(guest_mem.add(data_addr as usize), data_len as usize)
                    };
                    match self.disk.read_exact(buf) {
                        Ok(()) => 0, // VIRTIO_BLK_S_OK
                        Err(_) => 1, // VIRTIO_BLK_S_IOERR
                    }
                } else {
                    1
                }
            }
            VIRTIO_BLK_T_OUT => {
                // Write from guest memory to disk
                let offset = sector * 512;
                if self.disk.seek(SeekFrom::Start(offset)).is_ok() {
                    let buf = unsafe {
                        std::slice::from_raw_parts(guest_mem.add(data_addr as usize), data_len as usize)
                    };
                    match self.disk.write_all(buf) {
                        Ok(()) => 0,
                        Err(_) => 1,
                    }
                } else {
                    1
                }
            }
            _ => {
                2 // VIRTIO_BLK_S_UNSUPP
            }
        };

        // Descriptor 2 (or next in chain): status byte
        if data_flags & VRING_DESC_F_NEXT != 0 {
            idx = data_next;
            let (status_addr, _, _, _) = read_desc(guest_mem, self.queue_desc, idx);
            unsafe { *guest_mem.add(status_addr as usize) = status; }
        }
    }
}

// Helper: read a vring descriptor (16 bytes each: addr(u64), len(u32), flags(u16), next(u16))
fn read_desc(guest_mem: *mut u8, desc_table: u64, idx: u16) -> (u64, u32, u16, u16) {
    let base = desc_table + (idx as u64) * 16;
    let addr = read_u64(guest_mem, base);
    let len = read_u32(guest_mem, base + 8);
    let flags = read_u16(guest_mem, base + 12);
    let next = read_u16(guest_mem, base + 14);
    (addr, len, flags, next)
}

fn read_u16(guest_mem: *mut u8, addr: u64) -> u16 {
    unsafe {
        std::ptr::read_unaligned(guest_mem.add(addr as usize) as *const u16)
    }
}

fn read_u32(guest_mem: *mut u8, addr: u64) -> u32 {
    unsafe {
        std::ptr::read_unaligned(guest_mem.add(addr as usize) as *const u32)
    }
}

fn read_u64(guest_mem: *mut u8, addr: u64) -> u64 {
    unsafe {
        std::ptr::read_unaligned(guest_mem.add(addr as usize) as *const u64)
    }
}

fn write_u16(guest_mem: *mut u8, addr: u64, val: u16) {
    unsafe {
        std::ptr::write_unaligned(guest_mem.add(addr as usize) as *mut u16, val);
    }
}

fn write_u32(guest_mem: *mut u8, addr: u64, val: u32) {
    unsafe {
        std::ptr::write_unaligned(guest_mem.add(addr as usize) as *mut u32, val);
    }
}
