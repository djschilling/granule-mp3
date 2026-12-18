# SPDX-License-Identifier: LGPL-2.0-or-later
# Only used to build the separate trace CLI. The stock CLI and library
# are already built before this script runs. Default neural weights are off.
/st->p = cfg->flame;/a\
        if (getenv("TRACE_RESET")) st->p.reset_frame = atoi(getenv("TRACE_RESET"));\
        if (getenv("TRACE_AHEAD")) st->p.lookahead = Min(st->p.lookahead, Max(0, atoi(getenv("TRACE_AHEAD"))));
/if (st->count < st->cap) {/i\
    fprintf(stderr, "curve");\
    for (int j = 0; j < f->npts; ++j) fprintf(stderr, " %d %.9g", f->pt_bits[j], f->pt_D[j]);\
    fprintf(stderr, "\\n");
/budget = fq_plan(st,/a\
    fprintf(stderr, "plan %ld %d %d %d %d %.17g %d", st->nout, f->mean_bits, f->padding, gfc->sv_enc.ResvSize, gfc->sv_enc.ResvMax, st->l2_last, budget);\
    for (int j = 0; j <= st->rcap0; ++j) fprintf(stderr, " %.9g", st->Vfut[j]);\
    fprintf(stderr, "\\n");
/ResvFrameEnd(gfc, mean_bits);/a\
#include "bitstream_trace.inc"\
    fprintf(stderr, "end %d %d %d %d %d\\n", bits, l3_side->main_data_begin, l3_side->resvDrain_pre, l3_side->resvDrain_post, gfc->sv_enc.ResvSize);
/fq_frame_points(gfc, .*f->mean_bits + resv_max,/a\
#include "quant_trace.inc"
/st->prev_coded_ok = 1;/a\
        if (getenv("TRACE_QUANT")) {\
            fprintf(stderr, "F %ld", st->nout);\
            for (int c = 0; c < cfg->channels_out; c++) {\
                const fq_unit *u = &f->units[last_gr * 2 + c];\
                int bits = -1;\
                if (u->active && !u->is_short) {\
                    bits = 0;\
                    for (int b = 0; b < 22; b++) bits |= st->prev_coded[c][b] << b;\
                }\
                fprintf(stderr, " %d", bits);\
            }\
            fprintf(stderr, "\\n");\
        }
$a\
void trace_flame_mask(const lame_internal_flags *gfc, const gr_info *gi, FLOAT *xmin) {\
    fq_geom geom = {0};\
    fq_mask_model(gfc, &gfc->cfg.flame, &geom, gi, xmin);\
}
