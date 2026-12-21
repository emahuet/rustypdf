//! How much memory the pictures of the pages may take.

/// For all documents together. What is on screen is kept whatever its size.
pub const PICTURES: usize = 256 * 1024 * 1024;

/// A picture that can be drawn again: its size in memory, and how far it is from what is being
/// read (0: on screen, or about to be).
#[derive(Clone, Copy, Debug)]
pub struct Picture<K> {
    pub key: K,
    pub bytes: usize,
    pub far: u64,
}

/// The pictures to let go so that the others fit in `room`, the farthest first.
pub fn to_drop<K: Copy>(mut all: Vec<Picture<K>>, room: usize) -> Vec<K> {
    let mut total: usize = all.iter().map(|p| p.bytes).sum();
    if total <= room {
        return Vec::new();
    }
    all.retain(|p| p.far > 0);
    all.sort_by_key(|p| std::cmp::Reverse(p.far));
    let mut out = Vec::new();
    for p in all {
        if total <= room {
            break;
        }
        total -= p.bytes;
        out.push(p.key);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(key: u32, bytes: usize, far: u64) -> Picture<u32> {
        Picture { key, bytes, far }
    }

    #[test]
    fn the_farthest_go_first_and_no_more_than_needed() {
        let all = vec![picture(1, 40, 0), picture(2, 40, 3), picture(3, 40, 9), picture(4, 40, 1)];
        assert!(to_drop(all.clone(), 160).is_empty());
        assert_eq!(to_drop(all.clone(), 130), vec![3]);
        assert_eq!(to_drop(all, 80), vec![3, 2]);
    }

    #[test]
    fn what_is_on_screen_stays_even_over_the_limit() {
        // else it would be drawn and dropped without end
        assert_eq!(to_drop(vec![picture(1, 500, 0), picture(2, 10, 2)], 100), vec![2]);
    }
}
