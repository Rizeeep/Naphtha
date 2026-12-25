//! Local comparison switches. Performance work adapted from Larp More Better
//! v0.7.0-experimental (862f596), GPL-3.0. No launcher or save changes.
use std::sync::OnceLock;

fn flag(name: &str, fallback: bool) -> bool {
    match std::env::var(name).as_deref() {
        Ok("0" | "off" | "false") => false,
        Ok("1" | "on" | "true") => true,
        _ => fallback,
    }
}

#[inline]
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| flag("SUSPECT_LMB", true))
}

#[inline]
pub(crate) fn tables() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled() && flag("SUSPECT_LMB_TABLES", true))
}

#[inline]
pub(crate) fn kept() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled() && flag("SUSPECT_LMB_KEPT", true))
}

// set_heaps invalidates both slots unconditionally. This also covers a
// new heap allocated at the same address. The slow path pins the backing buffer.
#[inline]
pub(crate) fn cached(slot: (u64, u64), list: u64) -> Option<u64> {
    (slot.0 == list && slot.1 != 0).then_some(slot.1)
}

// The normal all-upload route keeps its allocation. Mixed batches retain
// the original relative order in both groups.
pub(crate) fn split<T>(items: Vec<T>, readback: impl Fn(&T) -> bool, reuse: bool) -> (Vec<T>, Vec<T>) {
    if reuse && !items.iter().any(&readback) {
        (Vec::new(), items)
    } else {
        items.into_iter().partition(readback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tables_only_answer_for_a_live_address_on_the_same_list() {
        assert_eq!(cached((41, 120), 41), Some(120));
        assert_eq!(cached((41, 120), 42), None);
        assert_eq!(cached((0, 0), 0), None);
        assert_eq!(cached((41, 0), 41), None);
    }
    #[test]
    fn uploads_keep_their_allocation_and_readbacks_stay_ordered() {
        let v = vec![2, 4, 6];
        let ptr = v.as_ptr();
        let (r, u) = split(v, |x| x % 2 == 1, true);
        assert!(r.is_empty());
        assert_eq!(ptr, u.as_ptr());
        for v in [vec![], vec![1], vec![2, 6], vec![2, 3, 5, 6, 8, 1]] {
            let classify = |x: &i32| *x % 2 == 1;
            assert_eq!(split(v.clone(), classify, false), split(v, classify, true));
        }
    }
}
