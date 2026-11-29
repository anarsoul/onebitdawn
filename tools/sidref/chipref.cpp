// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Vasily Khoruzhick

// reSIDfp, the reference chip, given a list of writes: `cargo sid-chip`
// builds this and holds the clock's chip to its sound
// (`tools/pack/examples/sidchip.rs`).
//
//     chipref 6581|8580 CLOCK RATE < writes > samples
//
// A line of the input is `CYCLE REGISTER VALUE`, the cycles from the
// start and in order, the numbers decimal; the last line is `CYCLE end`.
// The output is the samples, 16 bits each, the low byte first.

#include <residfp/residfp.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: chipref 6581|8580 CLOCK RATE < writes > samples\n");
        return 2;
    }
    bool is_8580 = !strcmp(argv[1], "8580");
    reSIDfp::residfp sid;
    sid.setChipModel(is_8580 ? reSIDfp::CSG8580 : reSIDfp::MOS6581);
    double clock = atof(argv[2]), rate = atof(argv[3]);

    if (!sid.setSamplingParameters(clock, reSIDfp::RESAMPLE, rate)) {
        fprintf(stderr, "chipref: the sampling parameters are refused\n");
        return 1;
    }
    sid.reset();
    sid.enableFilter(true);

    std::vector<short> buf;
    unsigned long long now = 0, at;
    char what[32];
    int value;
    while (scanf("%llu %31s", &at, what) == 2) {
        if (at < now) {
            fprintf(stderr, "chipref: cycle %llu after %llu\n", at, now);
            return 1;
        }
        // Some thousands of cycles at a go: a sample's worth of room each.
        while (at > now) {
            unsigned cycles = at - now > 20000 ? 20000 : (unsigned)(at - now);
            buf.resize((size_t)(cycles / clock * rate) + 16);
            int made = sid.clock(cycles, buf.data());
            fwrite(buf.data(), sizeof(short), made, stdout);
            now += cycles;
        }
        if (!strcmp(what, "end")) break;
        if (scanf("%d", &value) != 1) return 1;
        sid.write(atoi(what), (unsigned char)value);
    }
    return 0;
}
