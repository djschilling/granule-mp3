# Follow-up work

- [ ] Investigate encoding performance on Intel Macs after the 0.2.0 work. On the [Core i7-8700B runner](benchmarks/platforms/README.md), parallel Granule reached 0.41× FLAME throughput. Repeat the measurement on an idle Intel Mac, compare compiler flags and CPU features, then profile the serial encoder before changing code. Check both modes against the existing MP3 byte baselines.
