/* SPDX-License-Identifier: LGPL-2.0-or-later */
/* Development CLI only. Snapshot the model before stereo coding and
 * measure both masking stages on private copies of the LR spectra. */
if (getenv("TRACE_PSY")) {
    extern void trace_flame_mask(const lame_internal_flags *, const gr_info *, FLOAT *);
    static long frame_index;
    if (frame_index++ < atol(getenv("TRACE_PSY"))) {
        fprintf(stderr, "P %.9g\n", gfc->ATH->adjust_factor);
        for (int g = 0; g < 2; g++) {
            if (cfg->channels_out == 2)
                fprintf(stderr, "E %.9g %.9g %.9g %.9g %.9g\n", ms_ener_ratio[g],
                        pe[g][0], pe[g][1], pe_MS[g][0], pe_MS[g][1]);
            for (int c = 0; c < (cfg->channels_out == 2 ? 4 : 1); c++) {
                gr_info gi = gfc->l3_side.tt[g][c % 2];
                const III_psy_ratio *ratio = c < 2 ? &masking_LR[g][c] : &masking_MS[g][c-2];
                const int sh = gi.granule.block_type == SHORT_TYPE;
                const int n = sh ? 39 : 22;
                int k = 0;
                fprintf(stderr, "Y %d %d %d", g, c, gi.granule.block_type);
                for (int i = 0; i < n; i++) {
                    int b = sh ? i / 3 : i;
                    int start = sh ? gfc->scalefac_band.s[b] : gfc->scalefac_band.l[b];
                    int end = sh ? gfc->scalefac_band.s[b+1] : gfc->scalefac_band.l[b+1];
                    gi.granule.width[i] = end - start;
                    if (sh) {
                        for (int j = start; j < end; j++)
                            gi.granule.xr[k++] = gfc->l3_side.tt[g][c % 2].granule.xr[3*j+i%3];
                    }
                    fprintf(stderr, " %.9g %.9g",
                            sh ? ratio->en.s[b][i%3] : ratio->en.l[b],
                            sh ? ratio->thm.s[b][i%3] : ratio->thm.l[b]);
                }
                if (c < 2) {
                    FLOAT xmin[SFBMAX];
                    gi.granule.psy_lmax = sh ? 0 : 22;
                    gi.granule.sfb_smin = 0;
                    gi.granule.sfbmax = sh ? 36 : 21;
                    gi.granule.psymax = n;
                    calc_xmin(gfc, ratio, &gi, xmin);
                    for (int i = 0; i < n; i++) fprintf(stderr, " %.9g", xmin[i]);
                    trace_flame_mask(gfc, &gi, xmin);
                    for (int i = 0; i < n; i++) fprintf(stderr, " %.9g", xmin[i]);
                }
                fprintf(stderr, "\n");
            }
        }
    }
}
