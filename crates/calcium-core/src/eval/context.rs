use super::*;

/// Evaluation context: what is bound locally, what we are already inside of,
/// and whether unit definitions should expand.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    pub locals: HashMap<String, Expr>,
    /// Names currently being substituted. Guards against `r = r` and against
    /// mutually recursive definitions looping forever.
    pub active: Vec<String>,
    pub expand_units: bool,
    /// True while expanding the body of a prelude definition, where names
    /// resolve against the prelude before the document.
    pub in_prelude: bool,
    /// Expression nesting budget.
    pub depth: usize,
    /// How many function applications deep we are. Recursion is allowed — the
    /// Reference advertises it — so this is what actually bounds it.
    pub calls: usize,
    /// When present, every `±` encountered is replaced by an internal marker
    /// symbol and recorded here — the collection pass of error propagation.
    /// Shared, because sub-contexts (unit expansion inside a conversion)
    /// must feed the same table.
    pub pm: Option<std::rc::Rc<std::cell::RefCell<PmState>>>,
}

pub(super) const MAX_DEPTH: usize = 512;

/// How deep function application may recurse. The bound is the *stack*, not
/// patience: evaluation runs on whatever thread the embedding provides, and
/// an overflow aborts the whole process. macOS gives secondary threads
/// 512 KiB by default, where 200 levels of a release build already die; a
/// debug build fits under 100 levels in the 2 MiB of a test thread. Each
/// level is several evaluator frames, and they are not small. 64 holds
/// everywhere with room to spare, and is still far beyond what a document
/// plausibly recurses.
pub(super) const MAX_CALLS: usize = 64;

/// Work budget for one answer: every `eval_in` call, `simplify` call, and
/// rendered node burns one unit, and a dry tank turns the answer into an
/// error instead of a frozen editor. `MAX_CALLS` bounds recursion *depth*, but a recursive
/// definition whose base case never resolves (`if nn <= 1 ...`, a typo for
/// `n`) stays within that bound while the symbolic result — and the cost of
/// re-simplifying it on every unwind — keeps growing. Fuel is what bounds
/// the total. The costliest corpus answer burns ~35k units; the runaway
/// cases burn this whole budget in a fraction of a second.
const FUEL_BUDGET: usize = 250_000;

/// The answer shown when definitions refer to one another too deeply.
pub(crate) const DEPTH_ERROR: &str = "gave up: definitions nest too deeply";

/// The answer shown when the budget runs out.
pub(crate) const FUEL_ERROR: &str = "gave up: the computation kept growing";

thread_local! {
    /// Lives outside `Ctx` for the same reason as `solve::SOLVING`: the
    /// engine's own machinery builds fresh contexts mid-evaluation, and the
    /// budget has to survive them.
    static FUEL: std::cell::Cell<usize> = const { std::cell::Cell::new(FUEL_BUDGET) };
}

/// Refills the tank. The document loop calls this before every statement, so
/// one runaway answer cannot starve the rest of the document.
pub fn refuel() {
    FUEL.with(|fuel| fuel.set(FUEL_BUDGET));
}

/// Whether the tank is empty.
pub(crate) fn fuel_is_dry() -> bool {
    FUEL.with(|fuel| fuel.get() == 0)
}

/// Burns one unit; false once the tank is dry.
pub(crate) fn spend_fuel() -> bool {
    FUEL.with(|fuel| {
        let left = fuel.get();
        fuel.set(left.saturating_sub(1));
        left > 0
    })
}
