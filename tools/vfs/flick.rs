//! For the race test of the drive (`a_folder_that_flickers_leads_nowhere`):
//! turns an empty folder into a junction and back over one handle, as fast as
//! it goes. Written by the second reviewer (2026-12-18). The test compiles it;
//! it is no part of XNR, which has no unsafe code.
//!
//! flick DIR TARGET STOPFILE SPIN_ON SPIN_OFF: junction on and off over one handle, as fast as it goes.
use std::{ffi::c_void, os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle}};
#[link(name = "kernel32")]
extern "system" { fn DeviceIoControl(h: *mut c_void, c: u32, i: *const u8, n: u32, o: *mut u8, m: u32, r: *mut u32, p: *mut c_void) -> i32; }
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let f = std::fs::OpenOptions::new().access_mode(0x4000_0000).share_mode(7).custom_flags(0x0220_0000).open(&a[1]).unwrap();
    let t: Vec<u8> = std::ffi::OsString::from(format!("\\??\\{}", a[2])).encode_wide().flat_map(u16::to_le_bytes).collect();
    let mut on = Vec::new();
    on.extend(0xA000_0003u32.to_le_bytes()); on.extend((t.len() as u16 + 12).to_le_bytes()); on.extend([0, 0]);
    for x in [0, t.len() as u16, t.len() as u16 + 2, 0] { on.extend(x.to_le_bytes()); }
    on.extend(&t); on.extend([0; 4]);
    let off = [3u8, 0, 0, 0xA0, 0, 0, 0, 0];
    let io = |c: u32, b: &[u8]| { let mut r = 0; unsafe { DeviceIoControl(f.as_raw_handle() as _, c, b.as_ptr(), b.len() as u32, std::ptr::null_mut(), 0, &mut r, std::ptr::null_mut()) != 0 } };
    let spin = |n: u64| { let t = std::time::Instant::now(); while (t.elapsed().as_nanos() as u64) < n { std::hint::spin_loop() } };
    let (s_on, s_off): (u64, u64) = (a[4].parse().unwrap(), a[5].parse().unwrap());
    let (mut n, mut bad) = (0u64, 0u64);
    let start = std::time::Instant::now();
    loop {
        if n % 256 == 0 && std::path::Path::new(&a[3]).exists() { break }
        if !io(0x900A4, &on) { bad += 1 } spin(s_on);
        if !io(0x900AC, &off) { bad += 1 } spin(s_off);
        n += 1;
    }
    println!("toggles {n} failed {bad} per second {:.0}", n as f64 / start.elapsed().as_secs_f64());
}
