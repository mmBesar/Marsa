// SPDX-License-Identifier: GPL-3.0-or-later
//! Crash diagnostics. Marsa writes to disks, so if it ever dies from a signal
//! (a segmentation fault, say) it must say what it was doing, not just vanish.
//! `step` remembers the last thing started; the handler prints it.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

const CAP: usize = 200;

struct Buf(UnsafeCell<[u8; CAP]>);
// SAFETY: only used for best-effort crash messages; a torn read there is harmless.
unsafe impl Sync for Buf {}

static STEP: Buf = Buf(UnsafeCell::new([0; CAP]));
static LEN: AtomicUsize = AtomicUsize::new(0);

/// Remember what is being done now (shown if the program crashes).
pub fn step(what: &str) {
    let b = what.as_bytes();
    let n = b.len().min(CAP);
    // SAFETY: n <= CAP; see the `Sync` note above.
    unsafe {
        std::ptr::copy_nonoverlapping(b.as_ptr(), STEP.0.get().cast::<u8>(), n);
    }
    LEN.store(n, Ordering::Release);
}

fn raw_write(b: &[u8]) {
    // SAFETY: write(2) on stderr with a valid buffer; async-signal-safe.
    unsafe {
        libc::write(2, b.as_ptr().cast(), b.len());
    }
}

extern "C" fn on_crash(sig: libc::c_int) {
    let what: &[u8] = match sig {
        libc::SIGSEGV => b"a segmentation fault (or a stack overflow)",
        libc::SIGBUS => b"a bus error",
        libc::SIGILL => b"an illegal instruction (this program was built for a newer CPU)",
        _ => b"a fatal signal",
    };
    raw_write(b"\nmarsa: stopped by ");
    raw_write(what);
    raw_write(b". This is a bug in Marsa, not something you did.\nmarsa: last step: ");
    let n = LEN.load(Ordering::Acquire).min(CAP);
    // SAFETY: n <= CAP; a torn read only garbles the message.
    let s = unsafe { std::slice::from_raw_parts(STEP.0.get().cast::<u8>(), n) };
    raw_write(if s.is_empty() { b"(none yet)" } else { s });
    raw_write(b"\nmarsa: please send these two lines, and the output of: sudo dmesg | tail -3\n");
    // The handler resets itself (SA_RESETHAND); returning re-raises the signal
    // with the default action, so the shell still reports the crash.
}

/// Print a useful message if the process is killed by a signal like SIGSEGV.
pub fn install_crash_handler() {
    // SAFETY: plain sigaction setup. The handler only calls write(2).
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_crash as extern "C" fn(libc::c_int) as libc::sighandler_t;
        sa.sa_flags = libc::SA_RESETHAND | libc::SA_ONSTACK;
        libc::sigemptyset(&mut sa.sa_mask);
        for s in [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL] {
            libc::sigaction(s, &sa, std::ptr::null_mut());
        }
    }
}
