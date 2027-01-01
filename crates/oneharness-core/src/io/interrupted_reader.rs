//! Real signals for the tests of the socket readers: a child of this process
//! that ends interrupts whichever read is waiting, and no reader may take that
//! for its peer's word.

use std::time::Duration;

/// What `read` returns on this thread while `peer` runs on another. Each time
/// `peer` calls the function it is given, this thread is sent `SIGUSR1` again
/// and again, so that some arrive while its read waits.
pub(crate) fn with_interruptions<T>(
    peer: impl FnOnce(&dyn Fn()) + Send,
    read: impl FnOnce() -> T,
) -> T {
    extern "C" fn ignore(_signal: libc::c_int) {}
    let handler: extern "C" fn(libc::c_int) = ignore;
    // SAFETY: a zeroed `sigaction` is a valid one, with no flags: without
    // `SA_RESTART` the interrupted read returns `EINTR` on every Unix. The
    // handler does nothing, and nothing else in this crate takes SIGUSR1.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handler as libc::sighandler_t;
        assert_eq!(
            libc::sigaction(libc::SIGUSR1, &action, std::ptr::null_mut()),
            0
        );
    }
    // SAFETY: names the calling thread, which outlives every use of it: the
    // scope below joins the signalling thread before this function returns.
    let reader = unsafe { libc::pthread_self() } as usize;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            peer(&|| {
                for _ in 0..40 {
                    std::thread::sleep(Duration::from_millis(5));
                    // SAFETY: the thread is alive, as said above.
                    let sent =
                        unsafe { libc::pthread_kill(reader as libc::pthread_t, libc::SIGUSR1) };
                    assert_eq!(sent, 0);
                }
            });
        });
        read()
    })
}
