# SPDX-License-Identifier: LGPL-2.0-or-later
# Instrument only the development CLI in newmdct.c. The first call primes
# the delay line with zeros. Exclude it and the extra FLAME lookahead flush.
/wk = w0 + SUBBAND_LOOKBACK;/a\
    static long trace_frame = -1;\
    long const frame = trace_frame++;\
    int const trace = getenv("TRACE_ANALYSIS") && frame >= 0 && frame < atol(getenv("TRACE_ANALYSIS"));
/^mdct_sub48(/,$ {
    /^#if defined(MDCT_NEON) && defined(__aarch64__)/i\
            if (trace) {\
                fprintf(stderr, "S %ld %d %d %d %d", frame, ch, gr, gi->granule.block_type, gi->granule.mixed_block_flag);\
                for (int t = 0; t < SUBBAND_SAMPLES; t++)\
                    for (int b = 0; b < SBLIMIT; b++)\
                        fprintf(stderr, " %.9g", esv->sb_sample[ch][1 - gr][t][order[b]]);\
                fprintf(stderr, "\\n");\
            }
    /wk = w1 + SUBBAND_LOOKBACK;/i\
        if (trace) {\
            for (int g = 0; g < cfg->mode_gr; g++) {\
                fprintf(stderr, "M %ld %d %d", frame, ch, g);\
                for (int i = 0; i < SAMPLES_PER_GRANULE; i++)\
                    fprintf(stderr, " %.9g", gfc->l3_side.tt[g][ch].granule.xr[i]);\
                fprintf(stderr, "\\n");\
            }\
        }
}
