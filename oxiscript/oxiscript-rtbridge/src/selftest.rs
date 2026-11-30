//! Test hooks, compiled only with the `selftest` feature (never in a shipped blob).

#[cfg(target_arch = "wasm32")]
mod exports {
    use alloc::alloc::{alloc, dealloc, realloc, Layout};
    use alloc::vec::Vec;

    /// A real Rust panic (explicit `unwrap` of `None`): must end as trap kind 10.
    #[no_mangle]
    pub extern "C" fn oxb_selftest_panic(which: i32) -> i32 {
        let v: Vec<i32> = Vec::new();
        match which {
            0 => v.first().copied().unwrap(),
            1 => core::str::from_utf8(core::hint::black_box(&[0xffu8, 0xfe]))
                .map(|_| 0)
                .unwrap(),
            _ => v[which as usize],
        }
    }

    /// Allocates and frees blocks of every size/alignment class (alignments 1..4096, a
    /// realloc chain, many small blocks), checks alignment and content, and returns the
    /// number of checks that passed. Frees everything it allocated, so the runtime's live
    /// byte count is the same before and after.
    #[no_mangle]
    pub extern "C" fn oxb_selftest_alloc(rounds: i32) -> i32 {
        let mut ok = 0;
        for r in 0..rounds {
            for &align in &[1usize, 2, 4, 8, 16, 32, 64, 256, 4096] {
                for &size in &[1usize, 7, 8, 9, 24, 100, 300, 5000] {
                    let l = Layout::from_size_align(size, align).unwrap();
                    // SAFETY: layout is valid and non-zero; the block is used within its size.
                    unsafe {
                        let p = alloc(l);
                        assert!(!p.is_null());
                        if p as usize % align == 0 {
                            ok += 1;
                        }
                        for i in 0..size {
                            *p.add(i) = (i as u8) ^ (r as u8);
                        }
                        let q = realloc(p, l, size * 2);
                        assert!(!q.is_null());
                        let mut same = true;
                        for i in 0..size {
                            same &= *q.add(i) == ((i as u8) ^ (r as u8));
                        }
                        if same {
                            ok += 1;
                        }
                        dealloc(q, Layout::from_size_align(size * 2, align).unwrap());
                    }
                }
            }
            let mut v: Vec<Vec<u8>> = Vec::new();
            for i in 0..200 {
                v.push(alloc::vec![i as u8; (i % 37) + 1]);
            }
            ok += v.iter().filter(|x| x.iter().all(|b| *b == x[0])).count() as i32;
        }
        ok
    }
}
