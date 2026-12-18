/* SPDX-License-Identifier: LGPL-2.0-or-later */
/* Capture final quantizer output after polishing, before the stock writer.
 * Do not pass C's Huffman layout, header bytes or reservoir offsets to Rust. */
if (getenv("TRACE_BITSTREAM")) {
    if (getenv("TRACE_QUANT"))
        fprintf(stderr, "S %.17g %.9g %d %.9g %.9g\n", l2_used, D_used, st->count,
                st->est_b_ratio, st->rdoq_D_ratio);
    fprintf(stderr, "W %d %d\n", gfc->ov_enc.mode_ext, bits);
    for (int g = 0; g < 2; g++) {
        for (int c = 0; c < cfg->channels_out; c++) {
            const gr_info *gi = &l3_side->tt[g][c];
            const int short_block = gi->granule.block_type == SHORT_TYPE;
            fprintf(stderr, "V %d %d %d %d %d %d %d %d %d",
                    gi->granule.block_type, gi->quant.global_gain,
                    gi->quant.scalefac_scale, gi->quant.preflag,
                    gi->quant.scalefac_compress, gi->quant.subblock_gain[0],
                    gi->quant.subblock_gain[1], gi->quant.subblock_gain[2],
                    gi->quant.part2_length + gi->huffman.part2_3_length);
            for (int i = 0; i < (short_block ? 36 : 21); i++)
                fprintf(stderr, " %d", gi->quant.scalefac[i]);
            for (int i = 0; i < 576; i++)
                fprintf(stderr, " %d", gi->granule.xr[i] < 0 ?
                        -gi->quant.l3_enc[i] : gi->quant.l3_enc[i]);
            fprintf(stderr, "\n");
        }
    }
}
