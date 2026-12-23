// The proc macro of both kinds: `digest!(NAME: words...)` is `pub const NAME: (u64, usize, &str)`, computed in the
// compiler, by code that one back end or the other built.
use proc_macro::TokenStream;
use std::collections::BTreeMap;

#[proc_macro]
pub fn digest(input: TokenStream) -> TokenStream {
    let text = input.to_string();
    let (name, words) = text.split_once(':').expect("digest!(NAME: words)");
    let mut counts: BTreeMap<char, usize> = BTreeMap::new();
    for c in words.chars().filter(|c| c.is_alphanumeric()) {
        *counts.entry(c).or_default() += 1;
    }
    let hash = counts.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, (c, n)| (h ^ (*c as u64) ^ (*n as u64) << 32).wrapping_mul(0x100_0000_01b3));
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("pub const {}: (u64, usize, &str) = ({hash}, {}, {:?});", name.trim(), counts.len(), format!("{words} by {}", env!("CARGO_PKG_NAME")))
        .parse()
        .unwrap()
}
