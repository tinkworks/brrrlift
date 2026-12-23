//! At `opt-level = 0`: on Cranelift in the mixed build.

include!("../../shared/api.rs");
include!(concat!(env!("OUT_DIR"), "/built.rs"));
pm_plain::digest!(PM_PLAIN: the plain crate asks the plain macro);
pm_opt::digest!(PM_OPT: the plain crate asks the optimized macro);
