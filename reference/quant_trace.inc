/* SPDX-License-Identifier: LGPL-2.0-or-later */
/* Included only in the instrumented CLI after fq_frame_points.
 * Re-run the unpolished search on private copies. Never modify the encoder. */
if (getenv("TRACE_QUANT") && st->nout + st->count < atoi(getenv("TRACE_QUANT"))) {
    int const units = 2 * cfg->channels_out;
    double test_l2 = f->pt_l2[f->npts / 2];
    /* Optional space-separated log2 prices chosen by the Rust budget search. */
    char *prices = getenv("TRACE_PRICES");
    if (prices) {
        for (long i = 0; i <= st->nout + st->count; i++) {
            char *end;
            test_l2 = strtod(prices, &end);
            if (end == prices) abort();
            prices = end;
        }
    }
    float const lambda = (float) pow(2.0, test_l2);
    fprintf(stderr, "T %d %d %.9g\n", gfc->ov_enc.mode_ext, f->mode_ext, st->stereo_env);
    fprintf(stderr, "Q %d %d %.17g %.9g %.9g %.17g %.17g %d\n",
            f->mean_bits, f->mean_bits + resv_max, st->l2_center,
            st->proxy_b_ratio, st->proxy_D_ratio, l2c, test_l2, units);
    for (int j = 0; j < units; j++) {
        int const grq = j / cfg->channels_out, chq = j % cfg->channels_out;
        const fq_unit *src = &f->units[grq * 2 + chq];
        if (!src->active) { fprintf(stderr, "inactive\n"); continue; }
        fq_unit *u = malloc(sizeof(*u));
        fq_scratch *tmp = calloc(1, sizeof(*tmp));
        if (!u || !tmp) abort();
        *u = *src;
        gr_info gi = f->tt[grq][chq];
        fprintf(stderr, "U %d %d %u\n", gi.granule.block_type, u->nb, u->hyst_mask);
        for (int b = 0; b < u->nb; b++) {
            fprintf(stderr, "B %d %.9g %.9g %.9g %.9g", gi.granule.width[b],
                    u->xmin[b], u->wxa[b], u->kn[b], u->env_beta[b]);
            for (int i = u->start[b]; i < u->start[b+1]; i++)
                fprintf(stderr, " %.9g", gi.granule.xr[i]);
            fprintf(stderr, "\n");
        }
        fq_choice choice;
        u->ks = 1.0f;
        fq_set_lambda(&st->p, u, lambda);
        fq_search(&st->p, u, tmp, lambda, NULL, 0, 0, 0, &choice);
        int const real = fq_realize(gfc, &st->p, &gi, u, &choice, f->xrpow[grq][chq], 0);
        fprintf(stderr, "X %d %d %d %d %d %d %d %d %.9g %d", gi.quant.global_gain, gi.quant.scalefac_scale, gi.quant.preflag,
                gi.quant.scalefac_compress, gi.quant.subblock_gain[0], gi.quant.subblock_gain[1], gi.quant.subblock_gain[2], choice.estbits, choice.D, real);
        for (int i = 0; i < u->nsf; i++) fprintf(stderr, " %d", gi.quant.scalefac[i]);
        for (int i = 0; i < 576; i++) fprintf(stderr, " %d",
                gi.granule.xr[i] < 0 ? -gi.quant.l3_enc[i] : gi.quant.l3_enc[i]);
        fprintf(stderr, "\n");
        /* At the same price, measure coefficient RDOQ before frame polish. */
        if (getenv("TRACE_BITSTREAM")) {
            float d = choice.D;
            int bits = fq_rdoq(gfc, &st->p, &gi, u, &choice, f->xrpow[grq][chq],
                               lambda, 1.0f, &d, NULL, NULL, NULL, NULL);
            fprintf(stderr, "R %d %.9g", bits, d);
            for (int i = 0; i < 576; i++) fprintf(stderr, " %d",
                    gi.granule.xr[i] < 0 ? -gi.quant.l3_enc[i] : gi.quant.l3_enc[i]);
            fprintf(stderr, "\n");
        }
        free(tmp);
        free(u);
    }
    fprintf(stderr, "prices");
    for (int i = 0; i < f->npts; i++) fprintf(stderr, " %.9g", f->pt_l2[i]);
    fprintf(stderr, "\n");
}
