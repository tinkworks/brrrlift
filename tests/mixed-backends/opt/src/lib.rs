//! At `opt-level = 2` (the workspace's profile): on LLVM in brrrlift's default setting. It calls `plain` from here.

include!("../../shared/api.rs");
include!("../../shared/exercise.rs");
include!(concat!(env!("OUT_DIR"), "/built.rs"));
pm_plain::digest!(PM_PLAIN: the optimized crate asks the plain macro);
pm_opt::digest!(PM_OPT: the optimized crate asks the optimized macro);

/// `plain`'s API, called from this crate.
pub fn report() -> Vec<String> {
    exercise!(plain)
}
