mod dump_models;
mod dumps;
pub use dumps::{dump_sysex, dump_with, DumpOptions, DumpReport};

#[doc = sysex_doc!(models)]
pub fn models() -> Vec<&'static str> {
    dump_models::MODELS.to_vec()
}
