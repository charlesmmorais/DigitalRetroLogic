//! The MITS 88-DCDD 8" floppy disk controller and its drives.
//!
//! Three I/O ports, as the Altair's disk software uses them:
//!
//! | Port | In | Out |
//! | --- | --- | --- |
//! | 08h | status (active low): bit 0 ENWD ready for a write byte, 1 head may move, 2 head loaded, 3 drive selected and enabled, 5 interrupts enabled, 6 on track 0, 7 NRDA a read byte is ready | select drive 0-15 (bit 7: deselect) |
//! | 09h | sector position: bit 0 low at the start of a sector, bits 1-5 the sector | command: bit 0 step in, 1 step out, 2 load head, 3 unload head, 4/5 interrupts on/off, 6 head current, 7 start a write |
//! | 0Ah | next byte of the sector under the head | next byte to write |
//!
//! A disk has 77 tracks of 32 hard sectors of 137 bytes, stored one after
//! the other in the image (SIMH's and the Altair archives' `.dsk` format).
//! The disk turns one sector each time the sector register is read, as in
//! SIMH, so software that polls it sees every sector in turn.

/// Tracks on a disk.
pub const TRACKS: usize = 77;
/// Sectors on a track.
pub const SECTORS: usize = 32;
/// Bytes in a sector (header, data, trailer).
pub const SECTOR_BYTES: usize = 137;
/// Bytes of a disk image.
pub const DISK_BYTES: usize = TRACKS * SECTORS * SECTOR_BYTES;
/// Drives the controller addresses.
pub const DRIVES: usize = 16;

/// The status port.
pub const STATUS: u8 = 0x08;
/// The sector port.
pub const SECTOR: u8 = 0x09;
/// The data port.
pub const DATA: u8 = 0x0A;

/// A drive with an 8" disk in it.
#[derive(Clone, Debug, Default)]
pub struct Drive {
    /// The disk image (at least [`DISK_BYTES`]; extra bytes are kept).
    pub image: Vec<u8>,
    /// The disk was written to.
    pub dirty: bool,
    track: usize,
    sector: usize,
    head_loaded: bool,
}

impl Drive {
    /// A drive with `image` in it (padded to a whole disk).
    pub fn new(mut image: Vec<u8>) -> Drive {
        if image.len() < DISK_BYTES {
            image.resize(DISK_BYTES, 0xE5);
        }
        Drive {
            image,
            ..Drive::default()
        }
    }

    fn offset(&self) -> usize {
        (self.track * SECTORS + self.sector) * SECTOR_BYTES
    }
}

/// The controller.
#[derive(Clone, Debug, Default)]
pub struct Dcdd {
    /// Drives 0-15; `None` where no disk is mounted.
    pub drives: Vec<Option<Drive>>,
    selected: Option<usize>,
    /// Byte position in the sector under the head (`None`: at its start).
    pos: Option<usize>,
    writing: bool,
    interrupts: bool,
    /// Sectors read and written so far (for tests and lamps).
    pub sectors_read: u64,
    /// Sectors written.
    pub sectors_written: u64,
}

impl Dcdd {
    /// A controller with no disks.
    pub fn new() -> Dcdd {
        Dcdd {
            drives: vec![None; DRIVES],
            ..Dcdd::default()
        }
    }

    /// Puts a disk image in drive `n`.
    pub fn mount(&mut self, n: usize, image: Vec<u8>) {
        if self.drives.len() < DRIVES {
            self.drives.resize(DRIVES, None);
        }
        if let Some(d) = self.drives.get_mut(n) {
            *d = Some(Drive::new(image));
        }
    }

    /// Takes the disk out of drive `n` (with what was written to it).
    pub fn unmount(&mut self, n: usize) -> Option<Drive> {
        self.drives.get_mut(n).and_then(Option::take)
    }

    fn drive(&mut self) -> Option<&mut Drive> {
        let n = self.selected?;
        self.drives.get_mut(n).and_then(Option::as_mut)
    }

    /// Ends a write in progress.
    fn finish_write(&mut self) {
        if self.writing {
            self.writing = false;
            self.sectors_written += 1;
        }
    }

    /// An IN from the controller's ports.
    pub fn input(&mut self, port: u8) -> u8 {
        match port {
            STATUS => {
                let writing = self.writing;
                let interrupts = self.interrupts;
                let Some(d) = self.drive() else { return 0xFF };
                let mut s = 0xFFu8;
                if writing {
                    s &= !0x01;
                }
                s &= !0x02; // the head may always move
                if d.head_loaded {
                    s &= !0x04;
                    s &= !0x80; // a byte is always ready under a loaded head
                }
                s &= !0x08;
                if interrupts {
                    s &= !0x20;
                }
                if d.track == 0 {
                    s &= !0x40;
                }
                s
            }
            SECTOR => {
                self.finish_write();
                self.pos = None;
                let Some(d) = self.drive() else { return 0xFF };
                if !d.head_loaded {
                    return 0xFF;
                }
                d.sector = (d.sector + 1) % SECTORS;
                // Sector true (bit 0 low), the sector in bits 1-5.
                0xC0 | ((d.sector as u8) << 1)
            }
            DATA => {
                let pos = self.pos.unwrap_or(0);
                let Some(d) = self.drive() else { return 0xFF };
                let off = d.offset();
                let v = if pos < SECTOR_BYTES {
                    d.image.get(off + pos).copied().unwrap_or(0xFF)
                } else {
                    0xFF
                };
                if pos == 0 {
                    self.sectors_read += 1;
                }
                self.pos = Some(pos + 1);
                v
            }
            _ => 0xFF,
        }
    }

    /// An OUT to the controller's ports.
    pub fn output(&mut self, port: u8, v: u8) {
        match port {
            STATUS => {
                self.finish_write();
                self.pos = None;
                self.selected = if v & 0x80 != 0 {
                    None
                } else {
                    Some(usize::from(v & 0x0F))
                };
            }
            SECTOR => {
                if v & 0x10 != 0 {
                    self.interrupts = true;
                }
                if v & 0x20 != 0 {
                    self.interrupts = false;
                }
                let Some(d) = self.drive() else { return };
                if v & 0x01 != 0 && d.track < TRACKS - 1 {
                    d.track += 1;
                }
                if v & 0x02 != 0 && d.track > 0 {
                    d.track -= 1;
                }
                if v & 0x04 != 0 {
                    d.head_loaded = true;
                }
                if v & 0x08 != 0 {
                    d.head_loaded = false;
                }
                if v & 0x03 != 0 || v & 0x08 != 0 {
                    self.finish_write();
                    self.pos = None;
                }
                if v & 0x80 != 0 {
                    self.writing = true;
                    self.pos = Some(0);
                }
            }
            DATA => {
                if !self.writing {
                    return;
                }
                let pos = self.pos.unwrap_or(0);
                let Some(d) = self.drive() else { return };
                if pos < SECTOR_BYTES {
                    let off = d.offset() + pos;
                    if let Some(b) = d.image.get_mut(off) {
                        *b = v;
                        d.dirty = true;
                    }
                }
                self.pos = Some(pos + 1);
                if pos + 1 >= SECTOR_BYTES {
                    self.finish_write();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeks_reads_and_writes_sectors() {
        let mut img = vec![0u8; DISK_BYTES];
        // Track 2, sector 5 starts with 2, 5.
        let off = (2 * SECTORS + 5) * SECTOR_BYTES;
        img[off] = 2;
        img[off + 1] = 5;
        let mut c = Dcdd::new();
        c.mount(0, img);
        c.output(STATUS, 0);
        assert_eq!(c.input(STATUS) & 0x48, 0, "selected, on track 0");
        c.output(SECTOR, 0x04);
        assert_eq!(c.input(STATUS) & 0x84, 0, "head loaded, data ready");
        c.output(SECTOR, 0x01);
        c.output(SECTOR, 0x01);
        assert_eq!(c.input(STATUS) & 0x40, 0x40, "off track 0");
        loop {
            let s = c.input(SECTOR);
            if (s >> 1) & 0x1F == 5 {
                break;
            }
        }
        assert_eq!((c.input(DATA), c.input(DATA)), (2, 5));
        // Write the sector, then read it back.
        c.input(SECTOR);
        for _ in 0..31 {
            c.input(SECTOR);
        }
        c.output(SECTOR, 0x80);
        assert_eq!(c.input(STATUS) & 0x01, 0, "ready for write data");
        for i in 0..SECTOR_BYTES {
            c.output(DATA, i as u8);
        }
        let d = c.unmount(0).expect("disk");
        assert!(d.dirty);
        assert_eq!(&d.image[off..off + 4], &[0, 1, 2, 3]);
    }
}
