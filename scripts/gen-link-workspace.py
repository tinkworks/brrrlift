#!/usr/bin/env python3
"""Writes a workspace shaped like the build in issue 31: crates.io dependencies, a few large crates of its own, and
many integration-test binaries that each link all of them, so the links run side by side at the end of a cold
`cargo test --no-run`.

  gen-link-workspace.py <dir> [large crates (4)] [structs per crate (300)] [test binaries (14)]

The large crates are `big1`..`bigN`: serde-derived structs, each with a JSON round trip, all called from one function.
`app` has `tests/tNN.rs`, each calling every large crate and serializing a share of their structs itself. The
dependencies (serde, serde_json, regex, rand) are pinned in Cargo.toml; `cargo generate-lockfile` makes the lock.
Its Cargo.toml has the issue's profile: the dependencies at opt-level 2, the workspace's own crates at 0 with line
tables. Measure it with `scripts/measure-memory.py` (`MEASURE_DEPS_OPT=2`, which sets the same).
"""

import os
import sys


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


def big_crate(k, structs):
    out = ["use serde::{Deserialize, Serialize};", "use std::collections::BTreeMap;", ""]
    for i in range(structs):
        out.append(f"""#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct S{i} {{
    pub a{i}: u64,
    pub b: String,
    pub c: Vec<u32>,
    pub d: Option<f64>,
    pub e: BTreeMap<String, u32>,
    pub f: (i32, bool, char),
}}

impl S{i} {{
    pub fn new(n: u64) -> Self {{
        let mut e = BTreeMap::new();
        e.insert(format!("k{{}}", n % {i + 7}), (n as u32).wrapping_mul({i + 3}));
        Self {{ a{i}: n * {k}, b: format!("s{i}-{{n}}"), c: (0..(n % 5) as u32).collect(), d: Some(n as f64 / {i + 1}.0), e, f: (n as i32, n % 2 == 0, 'x') }}
    }}

    pub fn round_trip(&self) -> usize {{
        let text = serde_json::to_string(self).unwrap();
        let back: Self = serde_json::from_str(&text).unwrap();
        assert_eq!(&back, self);
        text.len()
    }}
}}
""")
    calls = "\n".join(f"    n += S{i}::new(seed + {i}).round_trip();" for i in range(structs))
    out.append(f"pub fn all(seed: u64) -> usize {{\n    let mut n = 0;\n{calls}\n    n\n}}\n")
    return "\n".join(out)


def main():
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    root = sys.argv[1]
    bigs = int(sys.argv[2]) if len(sys.argv) > 2 else 4
    structs = int(sys.argv[3]) if len(sys.argv) > 3 else 300
    tests = int(sys.argv[4]) if len(sys.argv) > 4 else 14
    names = [f"big{k}" for k in range(1, bigs + 1)]
    members = ", ".join(f'"{n}"' for n in names + ["app"])
    write(f"{root}/Cargo.toml", f"""[workspace]
resolver = "3"
members = [{members}]

# The issue's profile: the workspace's own crates at opt-level 0 with line tables, the dependencies at 2.
[profile.dev]
opt-level = 0
debug = "line-tables-only"

[profile.dev.package."*"]
opt-level = 2

[workspace.dependencies]
serde = {{ version = "=1.0.228", features = ["derive"] }}
serde_json = "=1.0.145"
regex = "=1.12.2"
rand = "=0.9.2"
""")
    write(f"{root}/rust-toolchain.toml", '[toolchain]\nchannel = "1.100.1"\nprofile = "minimal"\n')
    for k, name in enumerate(names, 1):
        write(f"{root}/{name}/Cargo.toml", f"""[package]
name = "{name}"
version = "0.1.0"
edition = "2024"

[dependencies]
serde.workspace = true
serde_json.workspace = true
""")
        write(f"{root}/{name}/src/lib.rs", big_crate(k, structs))
    deps = "\n".join(f'{n} = {{ path = "../{n}" }}' for n in names)
    write(f"{root}/app/Cargo.toml", f"""[package]
name = "app"
version = "0.1.0"
edition = "2024"

[dependencies]
{deps}
serde.workspace = true
serde_json.workspace = true
regex.workspace = true
rand.workspace = true
""")
    write(f"{root}/app/src/lib.rs", "pub fn words(text: &str) -> usize {\n    regex::Regex::new(r\"\\w+\").unwrap().find_iter(text).count()\n}\n")
    for t in range(1, tests + 1):
        calls_all = "\n".join(f"    n += {name}::all({t});" for name in names)
        own = "\n".join(
            f"    n += serde_json::to_value({names[(t + i) % bigs]}::S{(t * 7 + i * 13) % structs}::new({i})).unwrap().to_string().len();"
            for i in range(structs // 4)
        )
        write(f"{root}/app/tests/t{t:02}.rs", f"""#[test]
fn links_everything() {{
    let mut n = app::words("one two three");
{calls_all}
{own}
    n += rand::random::<u8>() as usize;
    assert!(n > 0);
}}
""")


main()
