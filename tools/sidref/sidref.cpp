// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

// The registers libsidplayfp, the reference, leaves a tune's SID with,
// as they change: `cargo sid-check` builds this and holds the
// converter's 6502 to it (`tools/pack/examples/sidcheck.rs`).
//
//     sidref FILE [SONG [SECONDS [STEP]]]
//
// SONG 0 is the file's first, STEP the cycles asked of the library
// between two looks at the registers. The library tells nobody of a
// write, so the tune is run STEP cycles at a time and a line printed
// whenever the registers are not what they were: the time in cycles,
// then each chip's 25 registers in hex. The first line is the song,
// the machine (`pal` or `ntsc`) and the chips.
//
// The time is from the samples made: what `play` is asked for is
// events, not cycles, and the library's own clock is in milliseconds.
// The lite chip makes a sample every (clock << 4) / rate sixteenths
// of a cycle, the division a whole number's (its `SID.cpp`), which is
// 20.5 cycles on a PAL machine; the end is held to the library's
// milliseconds, and the program fails if another library counts
// otherwise.

#include <sidplayfp/SidConfig.h>
#include <sidplayfp/SidInfo.h>
#include <sidplayfp/SidTune.h>
#include <sidplayfp/SidTuneInfo.h>
#include <sidplayfp/builders/sidlite.h>
#include <sidplayfp/sidplayfp.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>

static const unsigned RATE = 48000;
static const int REGS = 25;
static const int CHIPS = 3;

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: sidref FILE [SONG [SECONDS [STEP]]]\n");
        return 2;
    }
    unsigned song = argc > 2 ? atoi(argv[2]) : 0;
    double seconds = argc > 3 ? atof(argv[3]) : 60;
    unsigned step = argc > 4 ? atoi(argv[4]) : 200;

    sidplayfp engine;
    // The chip's sound is not what is asked: the cheapest.
    SIDLiteBuilder builder("lite");
    SidConfig cfg = engine.config();
    cfg.sidEmulation = &builder;
    cfg.frequency = RATE;
    // The same every run: the default is a random one.
    cfg.powerOnDelay = 0;
    if (!engine.config(cfg)) {
        fprintf(stderr, "config: %s\n", engine.error());
        return 1;
    }
    SidTune tune(argv[1]);
    if (!tune.getStatus()) {
        fprintf(stderr, "tune: %s\n", tune.statusString());
        return 1;
    }
    tune.selectSong(song);
    if (!engine.load(&tune)) {
        fprintf(stderr, "load: %s\n", engine.error());
        return 1;
    }
    const SidTuneInfo *info = tune.getInfo();
    unsigned chips = engine.installedSIDs();
    if (chips > CHIPS) chips = CHIPS;
    // The machine the library chose, by the speed it names.
    const char *speed = engine.info().speedString();
    bool ntsc = strstr(speed, "NTSC") != nullptr;
    unsigned long long clock = ntsc ? 1022727 : 985248;
    unsigned long long sixteenths = (clock << 4) / RATE;
    printf("# song %u of %u %s chips %u (%s)\n", info->currentSong(), info->songs(), ntsc ? "ntsc" : "pal", chips, speed);

    unsigned char was[CHIPS][32], now[CHIPS][32];
    memset(was, 0, sizeof was);
    memset(now, 0, sizeof now);
    unsigned long long samples = 0, limit = (unsigned long long)(seconds * clock);
    while (samples * sixteenths >> 4 < limit) {
        int made = engine.play(step);
        if (made < 0) {
            fprintf(stderr, "play: %s\n", engine.error());
            return 1;
        }
        samples += made;
        bool changed = false;
        for (unsigned chip = 0; chip < chips; chip++) {
            engine.getSidStatus(chip, now[chip]);
            changed |= memcmp(was[chip], now[chip], REGS) != 0;
        }
        if (!changed) continue;
        printf("%llu", samples * sixteenths >> 4);
        for (unsigned chip = 0; chip < chips; chip++) {
            putchar(' ');
            for (int r = 0; r < REGS; r++) printf("%02x", now[chip][r]);
        }
        putchar('\n');
        memcpy(was, now, sizeof was);
    }
    long long counted = samples * sixteenths >> 4, told = (long long)engine.timeMs() * clock / 1000;
    if (llabs(counted - told) > 2 * (long long)clock / 1000 + 2 * step) {
        fprintf(stderr, "the time counted, %lld cycles, is not the library's, %lld\n", counted, told);
        return 1;
    }
    return 0;
}
