#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| karastella_fuzz::reader(karastella_core::formats::FormatId::Simple, data));
