use super::*;

thread_local! {
    /// Whether the evaluation in flight consulted the ambient locals frame.
    /// A definition whose body did cannot be cached: the cache is keyed by
    /// name alone, and locals vary between references. Lives outside `Ctx`
    /// for the same reason as `FUEL`: the engine's own machinery builds
    /// fresh contexts mid-evaluation, and the flag has to survive them.
    /// `apply` discards its body's reads — its bindings come from arguments
    /// whose own evaluation already reported to the caller's frame.
    pub(super) static FRAME_TAINT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether it hit a truncation no frame absorbs — depth, fuel, the
    /// recursion limit — leaving something other than the value the source
    /// denotes. Poisons caching all the way up.
    pub(super) static HARD_TAINT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Non-zero while evaluating under artificially suppressed names — the
    /// solver's `eval_suppressing` — where a cached value could hand back a
    /// suppressed name already folded in. The cache stands aside entirely.
    pub(super) static CACHE_OFF: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Names met while already being substituted, each tagged with the
    /// expansion frame the reference sat in. A base unit is `s = s`: its own
    /// body hits its own guard on every expansion, identically in every
    /// context, so a frame absorbs hits on its own name made directly inside
    /// it. What a frame cannot absorb — a hit on some *other* name, or on its
    /// own through an intermediate expansion, both the signature of a cycle —
    /// marks the value context-dependent, and it bubbles up uncached.
    pub(super) static ACTIVE_HITS: std::cell::RefCell<Vec<(String, u64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// The innermost expansion frame in flight, 0 when none.
    static FRAME_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static NEXT_FRAME_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One name's expansion underway: `eval_var` unfolding a definition body, or
/// `apply` running one against bindings.
pub(super) struct ExpansionFrame {
    mark: usize,
    id: u64,
    parent: u64,
}

pub(super) fn enter_frame() -> ExpansionFrame {
    let id = NEXT_FRAME_ID.with(|next| {
        let id = next.get() + 1;
        next.set(id);
        id
    });
    ExpansionFrame {
        mark: ACTIVE_HITS.with(|hits| hits.borrow().len()),
        id,
        parent: FRAME_ID.with(|frame| frame.replace(id)),
    }
}

/// Closes the frame, absorbing the hits that are its own name referencing
/// itself directly. True when nothing context-dependent remains: every other
/// hit is left for the frames above to fail on in turn.
pub(super) fn exit_frame(frame: ExpansionFrame, name: &str) -> bool {
    FRAME_ID.with(|current| current.set(frame.parent));
    ACTIVE_HITS.with(|hits| {
        let mut hits = hits.borrow_mut();
        let mut tail = hits.split_off(frame.mark);
        tail.retain(|(hit, owner)| !(*owner == frame.id && hit == name));
        let clean = tail.is_empty();
        hits.append(&mut tail);
        clean
    })
}

/// A reference resolved symbolically because the name is being substituted
/// somewhere above: remembered against the frame it happened in.
pub(super) fn record_active_hit(name: &str) {
    ACTIVE_HITS.with(|hits| {
        hits.borrow_mut()
            .push((name.to_string(), FRAME_ID.with(|frame| frame.get())));
    });
}

/// Clears the taint machinery between documents. Absorbed hits are removed as
/// frames close, but a few paths leave residue by design — hits on suppressed
/// or local names that no frame owns — and it should not outlive the
/// evaluation that made it.
pub(crate) fn reset_taints() {
    FRAME_TAINT.with(|taint| taint.set(false));
    HARD_TAINT.with(|taint| taint.set(false));
    ACTIVE_HITS.with(|hits| hits.borrow_mut().clear());
    FRAME_ID.with(|frame| frame.set(0));
}

/// Holds the cache aside for a dynamic extent, restoring on drop so a panic
/// unwinding through the FFI guard cannot leave it off for the thread.
pub(super) struct CacheOffGuard;

impl CacheOffGuard {
    pub(super) fn hold() -> CacheOffGuard {
        CACHE_OFF.with(|off| off.set(off.get() + 1));
        CacheOffGuard
    }
}

impl Drop for CacheOffGuard {
    fn drop(&mut self) {
        CACHE_OFF.with(|off| off.set(off.get().saturating_sub(1)));
    }
}

/// Evaluated definition bodies, so a name referenced two hundred times — an
/// arrow line per reference, a plot sample per reference — derives its chain
/// once. Keyed by name under each (expand_units, in_prelude) pair, since both
/// change what a body evaluates to. Only values whose derivation touched
/// nothing contextual are admitted; any redefinition clears the table.
#[derive(Debug, Default)]
pub(super) struct ValueCache(std::sync::Mutex<[HashMap<String, Expr>; 4]>);

/// A clone is a fresh environment about to diverge; it starts cold rather
/// than share or copy answers.
impl Clone for ValueCache {
    fn clone(&self) -> ValueCache {
        ValueCache::default()
    }
}

impl ValueCache {
    fn slot(ctx: &Ctx) -> usize {
        (ctx.expand_units as usize) | ((ctx.in_prelude as usize) << 1)
    }

    pub(super) fn get(&self, ctx: &Ctx, name: &str) -> Option<Expr> {
        self.0.lock().unwrap()[Self::slot(ctx)].get(name).cloned()
    }

    pub(super) fn put(&self, ctx: &Ctx, name: &str, value: Expr) {
        self.0.lock().unwrap()[Self::slot(ctx)].insert(name.to_string(), value);
    }

    pub(super) fn clear(&self) {
        for slot in self.0.lock().unwrap().iter_mut() {
            slot.clear();
        }
    }
}
