//! Generational handle table: opaque `u32` ids a guest can hold but not forge
//! into access to anything it was not given.
//!
//! Layout of a handle: bits 0..16 = slot index + 1 (so 0 is never valid),
//! bits 16..31 = generation (bit 31 is always 0 so a handle is a positive
//! `i32`). Freeing a slot bumps its generation, so a stale handle fails.
//! The generation wraps after 32768 reuses of one slot; every slot starts at
//! a caller-supplied `seed` so handles of different instances differ.
//!
//! The encoded value is XORed with a 31-bit mask; the one (slot, generation)
//! pair whose encoding would be 0 is skipped by bumping that slot's
//! generation, so 0 is never a valid handle (ABI: handle 0 = "no handle").

const GEN_MASK: u32 = 0x7FFF;
/// Largest number of simultaneously live entries in one table.
pub const MAX_HANDLES: usize = 0xFFFF;

struct Entry<T> {
    generation: u32,
    value: Option<T>,
}

pub struct HandleTable<T> {
    entries: Vec<Entry<T>>,
    free: Vec<u32>,
    live: usize,
    cap: usize,
    seed: u32,
    /// XOR mask applied to every handle so its value reveals neither slot
    /// order nor generation (opaque; derived from the seed).
    mask: u32,
}

/// SplitMix64 finaliser: cheap, deterministic seed mixing (not a CSPRNG).
pub fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl<T> HandleTable<T> {
    /// `cap` is the maximum number of live entries (clamped to [`MAX_HANDLES`]).
    pub fn new(cap: usize, seed: u64) -> Self {
        let m = mix(seed);
        HandleTable {
            entries: Vec::new(),
            free: Vec::new(),
            live: 0,
            cap: cap.min(MAX_HANDLES),
            seed: (m as u32) & GEN_MASK,
            mask: ((m >> 32) as u32) & 0x7FFF_FFFF,
        }
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    fn encode(&self, index: usize, generation: u32) -> u32 {
        (((generation & GEN_MASK) << 16) | (index as u32 + 1)) ^ self.mask
    }

    /// Test-only: a table with a chosen first generation and mask.
    #[cfg(test)]
    fn with_mask(cap: usize, seed_gen: u32, mask: u32) -> Self {
        HandleTable {
            entries: Vec::new(),
            free: Vec::new(),
            live: 0,
            cap: cap.min(MAX_HANDLES),
            seed: seed_gen & GEN_MASK,
            mask: mask & 0x7FFF_FFFF,
        }
    }

    fn decode(&self, h: u32) -> Option<(usize, u32)> {
        if h == 0 || h >> 31 != 0 {
            return None;
        }
        let h = h ^ self.mask;
        let idx = h & 0xFFFF;
        if idx == 0 {
            return None;
        }
        Some((idx as usize - 1, (h >> 16) & GEN_MASK))
    }

    /// Insert; `None` when the table is full.
    pub fn insert(&mut self, value: T) -> Option<u32> {
        if self.live >= self.cap {
            return None;
        }
        let index = if let Some(i) = self.free.pop() {
            i as usize
        } else {
            self.entries.push(Entry {
                generation: self.seed,
                value: None,
            });
            self.entries.len() - 1
        };
        // the mask is fixed, so for one slot exactly one generation encodes to 0: skip it
        if self.encode(index, self.entries[index].generation) == 0 {
            let e = &mut self.entries[index];
            e.generation = (e.generation + 1) & GEN_MASK;
        }
        let generation = {
            let e = &mut self.entries[index];
            e.value = Some(value);
            e.generation
        };
        self.live += 1;
        Some(self.encode(index, generation))
    }

    pub fn get(&self, h: u32) -> Option<&T> {
        let (i, g) = self.decode(h)?;
        let e = self.entries.get(i)?;
        if e.generation != g {
            return None;
        }
        e.value.as_ref()
    }

    pub fn get_mut(&mut self, h: u32) -> Option<&mut T> {
        let (i, g) = self.decode(h)?;
        let e = self.entries.get_mut(i)?;
        if e.generation != g {
            return None;
        }
        e.value.as_mut()
    }

    pub fn remove(&mut self, h: u32) -> Option<T> {
        let (i, g) = self.decode(h)?;
        let e = self.entries.get_mut(i)?;
        if e.generation != g {
            return None;
        }
        let v = e.value.take()?;
        e.generation = (e.generation + 1) & GEN_MASK;
        self.free.push(i as u32);
        self.live -= 1;
        Some(v)
    }

    pub fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.value.as_ref().map(|v| (self.encode(i, e.generation), v)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_and_forged() {
        let mut t = HandleTable::new(4, 7);
        let a = t.insert("a").unwrap();
        assert_eq!(t.get(a), Some(&"a"));
        assert_eq!(t.remove(a), Some("a"));
        assert_eq!(t.get(a), None);
        let b = t.insert("b").unwrap();
        assert_ne!(a, b);
        assert_eq!(t.get(a), None);
        assert_eq!(t.get(0), None);
        assert_eq!(t.get(u32::MAX), None);
        assert_eq!(t.get(0x8000_0001), None);
        assert_eq!(t.get(b ^ 0x10000), None);
        let t2: HandleTable<u8> = HandleTable::new(4, 8);
        let mut t1 = HandleTable::new(4, 7);
        let mut t2 = t2;
        assert_ne!(t1.insert(1u8), t2.insert(1u8), "seed changes the value");
    }

    /// BA-W-01: a mask equal to the encoding of (slot 0, first generation) used to
    /// hand out handle 0, which `decode` accepted.
    #[test]
    fn handle_zero_is_never_issued_nor_accepted() {
        let g = 0x1234;
        let mask = (g << 16) | 1;
        let mut t = HandleTable::with_mask(4, g, mask);
        assert_eq!(t.get(0), None, "0 decodes to nothing even before any insert");
        let a = t.insert("a").unwrap();
        assert_ne!(a, 0, "colliding encoding must be skipped");
        assert_eq!(t.get(a), Some(&"a"));
        assert_eq!(t.get(0), None);
        assert_eq!(t.remove(0), None);
        // the slot's generation wraps back to the colliding value after 32768 reuses: still never 0
        assert_eq!(t.remove(a), Some("a"));
        for _ in 0..(GEN_MASK as usize + 2) {
            let h = t.insert("x").unwrap();
            assert_ne!(h, 0);
            assert_eq!(t.get(0), None);
            assert_eq!(t.remove(h), Some("x"));
        }
        // opacity: the issued values do not reveal slot order or generation in the clear
        let mut t = HandleTable::new(16, 42);
        let hs: Vec<u32> = (0..8).map(|i| t.insert(i).unwrap()).collect();
        assert!(hs.iter().all(|&h| h != 0 && h >> 31 == 0));
        assert!(hs.windows(2).any(|w| w[1] != w[0] + 1), "handles are not sequential");
        for (i, &h) in hs.iter().enumerate() {
            assert_eq!(t.get(h), Some(&i));
        }
    }

    /// Stage 8.IR2 S1 (spec 3.2, R4-01/R5-03): the same guarantee for a slot that is *reused* (the colliding
    /// generation is reached after a `remove`, not at the first `insert`), checked through every accessor, with
    /// the mask set directly so the test is deterministic instead of a loop over seeds that would hit the case with
    /// probability about 2^-31.
    #[test]
    fn handle_zero_is_skipped_for_a_reused_slot_and_every_accessor_agrees() {
        let g = 0x0042;
        // slot 0 collides at generation g + 1, which a fresh insert does not use
        let mask = ((g + 1) << 16) | 1;
        let mut t = HandleTable::with_mask(4, g, mask);
        let first = t.insert("first").unwrap();
        assert_ne!(first, 0);
        assert_eq!(t.remove(first), Some("first"));
        assert_eq!(t.get(first), None, "the old handle of a freed slot is stale");
        let h = t.insert("second").unwrap();
        assert_ne!(h, 0, "the colliding generation is bumped once more by insert");
        assert_ne!(h, first);
        assert_eq!(t.get(h), Some(&"second"));
        assert_eq!(t.get_mut(h).map(|v| *v), Some("second"));
        assert_eq!(t.get(0), None);
        assert_eq!(t.get_mut(0), None);
        assert_eq!(t.iter().collect::<Vec<_>>(), vec![(h, &"second")], "iter yields the issued handle, not 0");
        assert_eq!(t.remove(0), None);
        assert_eq!(t.remove(h), Some("second"));
        assert!(t.is_empty());
    }

    /// The same for a fresh `insert` of slot 0 (the case BA-W-01 found), through `iter` and `remove` as well.
    #[test]
    fn handle_zero_is_skipped_for_a_fresh_slot_and_every_accessor_agrees() {
        let g = 0x0007;
        let mask = (g << 16) | 1;
        let mut t = HandleTable::with_mask(4, g, mask);
        let h = t.insert("v").unwrap();
        assert_ne!(h, 0);
        assert_eq!(t.get(h), Some(&"v"));
        assert_eq!(t.get(0), None);
        assert_eq!(t.iter().collect::<Vec<_>>(), vec![(h, &"v")]);
        assert_eq!(t.remove(h), Some("v"));
        assert_eq!(t.remove(0), None);
    }

    /// Opacity is kept: the low 16 bits of an issued handle are masked, so they are not the slot number plus one
    /// (a mask with non-zero low bits), and the full 31-bit mask is used.
    #[test]
    fn issued_handles_are_masked_in_the_low_bits_too() {
        let mut t = HandleTable::with_mask(8, 5, 0x1234_5A5A);
        let hs: Vec<u32> = (0..4).map(|i| t.insert(i).unwrap()).collect();
        for (i, &h) in hs.iter().enumerate() {
            assert_ne!(h & 0xFFFF, i as u32 + 1, "the slot number is not visible in the clear");
            assert_eq!(h >> 31, 0, "bit 31 stays clear: a handle is a positive i32");
            assert_eq!(t.get(h), Some(&(i as i32)));
        }
        assert!(hs.iter().any(|&h| h >> 16 > 0x7FFF || h >> 16 != 5), "the generation is masked as well");
    }

    #[test]
    fn capacity() {
        let mut t = HandleTable::new(2, 0);
        assert!(t.insert(1).is_some());
        assert!(t.insert(2).is_some());
        assert!(t.insert(3).is_none());
    }
}
