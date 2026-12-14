# station

The program that [chapter 18 of the tutorial](../../docs/learn/18-a-complete-program.md) builds step by step: a report on a day of temperature readings. The code is the chapter's, block for block, so the source positions the chapter quotes from `struck inspect performance` point at these files.

```text
examples/station/
├── struck.json           the manifest `struck init station` writes
├── types/main.srd        table Reading, union Band, record Report
├── src/main.sr           makeReadings, band, isHot, fromStation, report, calibrate, main, measure
└── tests/main.tests.sr   the chapter's four tests
```

- `struck run start` builds and runs it.
- `struck test` runs the tests.
- `struck inspect performance --entry measure` shows the fused chain and the parallel loop.

## Expected output

```text
station 0 has 250 readings
1000 readings, mean 20.0, 250 hot
```
