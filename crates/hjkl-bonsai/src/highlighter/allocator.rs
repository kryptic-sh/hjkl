//! Tree-sitter C allocator setup using mimalloc on non-wasm targets.

/// Route tree-sitter's C-side `malloc/calloc/realloc/free` through mimalloc on
/// non-wasm targets.
///
/// `#[global_allocator]` only redirects Rust's `alloc::*`; tree-sitter's C core
/// keeps calling libc unless its allocator callbacks are replaced. Installing
/// mimalloc's shaves roughly 8% off a cold parse of a 100 KB source file
/// (measured on Linux/glibc, release, `Highlighter::parse_initial`).
///
/// # Safety
///
/// `ts_set_allocator` overwrites four process-global C function pointers, and
/// every tree-sitter object frees itself through whichever `free` was
/// installed when it was allocated. So:
///
/// - Call this **before any other tree-sitter API call in the process**,
///   including every `hjkl-bonsai` entry point. An object allocated by libc
///   `malloc` and later released through `mi_free` (or the reverse) corrupts
///   the heap — typically a SIGSEGV inside the allocator, far from the swap.
/// - Call it **before starting any thread that touches tree-sitter**: the
///   writes are plain, unsynchronized stores, so a concurrent tree-sitter call
///   in another thread is a data race.
///
/// The natural call site is the first statement of `main`. A second call is a
/// no-op (a `Once` guards the swap), so the contract only has to hold for the
/// first one.
///
/// This is deliberately *not* called from anywhere inside this crate: no
/// library entry point can know it is the first tree-sitter use in the
/// process, which is exactly what the contract requires.
#[cfg(not(target_family = "wasm"))]
pub unsafe fn install_mimalloc_allocator() {
    use std::ffi::c_void;
    use std::sync::Once;
    static INIT: Once = Once::new();

    unsafe extern "C" fn ts_mi_malloc(size: usize) -> *mut c_void {
        unsafe { libmimalloc_sys::mi_malloc(size) }
    }
    unsafe extern "C" fn ts_mi_calloc(nmemb: usize, size: usize) -> *mut c_void {
        // mimalloc exposes `mi_zalloc(size)` (single-arg, zeroed) but not the
        // two-arg `mi_calloc(nmemb, size)` symbol. Compute the product with
        // overflow check — C's `calloc` returns NULL on overflow.
        match nmemb.checked_mul(size) {
            Some(total) => unsafe { libmimalloc_sys::mi_zalloc(total) },
            None => std::ptr::null_mut(),
        }
    }
    unsafe extern "C" fn ts_mi_realloc(ptr: *mut c_void, size: usize) -> *mut c_void {
        unsafe { libmimalloc_sys::mi_realloc(ptr, size) }
    }
    unsafe extern "C" fn ts_mi_free(ptr: *mut c_void) {
        unsafe { libmimalloc_sys::mi_free(ptr) }
    }

    INIT.call_once(|| unsafe {
        tree_sitter::set_allocator(Some(tree_sitter::Allocator {
            malloc: ts_mi_malloc,
            calloc: ts_mi_calloc,
            realloc: ts_mi_realloc,
            free: ts_mi_free,
        }));
    });
}

/// Wasm targets keep tree-sitter's default allocator callbacks; this is a
/// no-op so callers need no `cfg` of their own.
///
/// # Safety
///
/// Nothing to uphold here — the non-wasm counterpart documents the contract.
#[cfg(target_family = "wasm")]
pub unsafe fn install_mimalloc_allocator() {}
