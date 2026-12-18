// SPDX-License-Identifier: LGPL-2.0-or-later
//! Minimal declarations from the pinned lame/include/lame.h.
use std::ffi::{c_char, c_int, c_short, c_void};

type Handle = *mut c_void;
unsafe extern "C" {
    pub fn lame_init() -> Handle;
    pub fn lame_close(g: Handle) -> c_int;
    pub fn lame_set_in_samplerate(g: Handle, hz: c_int) -> c_int;
    pub fn lame_set_out_samplerate(g: Handle, hz: c_int) -> c_int;
    pub fn lame_set_num_channels(g: Handle, count: c_int) -> c_int;
    pub fn lame_set_mode(g: Handle, mode: c_int) -> c_int;
    pub fn lame_set_VBR(g: Handle, mode: c_int) -> c_int;
    pub fn lame_set_brate(g: Handle, kbps: c_int) -> c_int;
    pub fn lame_set_quality(g: Handle, quality: c_int) -> c_int;
    pub fn lame_set_bWriteVbrTag(g: Handle, enabled: c_int) -> c_int;
    pub fn lame_set_write_id3tag_automatic(g: Handle, enabled: c_int);
    pub fn lame_set_flame_option(g: Handle, name: *const c_char, value: f64) -> c_int;
    pub fn lame_init_params(g: Handle) -> c_int;
    pub fn lame_encode_buffer(
        g: Handle,
        left: *const c_short,
        right: *const c_short,
        samples: c_int,
        out: *mut u8,
        capacity: c_int,
    ) -> c_int;
    pub fn lame_encode_buffer_interleaved(
        g: Handle,
        pcm: *mut c_short,
        samples: c_int,
        out: *mut u8,
        capacity: c_int,
    ) -> c_int;
    pub fn lame_encode_flush(g: Handle, out: *mut u8, capacity: c_int) -> c_int;
}
