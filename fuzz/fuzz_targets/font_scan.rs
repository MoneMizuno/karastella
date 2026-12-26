#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| karastella_fuzz::font_scan(data));
