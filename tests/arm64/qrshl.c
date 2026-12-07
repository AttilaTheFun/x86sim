// Saturating / rounding shifts by register and the rounding narrowing shifts by immediate (#216: SQRSHL in quantized
// TFLite aborted as an unimplemented instruction): every arrangement and scalar size of SQRSHL, UQRSHL, SQSHL, UQSHL,
// SRSHL, URSHL, and SQRSHRN, SQRSHRUN, UQRSHRN, SQSHRN, SQSHRUN, UQSHRN, RSHRN (scalar, vector and the "2" forms) on
// edge values (min, max, 0, +-1, shifts -128..127, shift bytes with garbage above the low byte) plus random lanes.
// Each result and FPSR.QC is checked against Arm's pseudocode (below) and hashed.
// Line: <name> <mismatches> <hash>. qrshl.expected is the output in Apple's simulator; under x86Sim compare line by
// line (tests/arm64/run.sh qrshl.sim | diff - tests/arm64/qrshl.expected).
// Build: $SIMCC -O1 -o qrshl.sim qrshl.c (build/linux-env.sh)
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef __int128 i128;
typedef struct { uint8_t b[16]; } V;
typedef void (*Fn)(V *d, const V *n, const V *m, uint64_t *fpsr);

#define OP(fn, insn)                                                                                                   \
    static void fn(V *d, const V *n, const V *m, uint64_t *fpsr) {                                                    \
        uint64_t f;                                                                                                    \
        __asm__ volatile("ldr q0, [%1]\n ldr q1, [%2]\n ldr q2, [%3]\n msr fpsr, xzr\n" insn "\n mrs %0, fpsr\n"      \
                         "str q2, [%3]"                                                                                \
                         : "=&r"(f) : "r"(n), "r"(m), "r"(d) : "v0", "v1", "v2", "memory");                            \
        *fpsr = f;                                                                                                     \
    }

#define REG3(name)                                                                                                     \
    OP(name##_8b, #name " v2.8b, v0.8b, v1.8b") OP(name##_16b, #name " v2.16b, v0.16b, v1.16b")                        \
    OP(name##_4h, #name " v2.4h, v0.4h, v1.4h") OP(name##_8h, #name " v2.8h, v0.8h, v1.8h")                            \
    OP(name##_2s, #name " v2.2s, v0.2s, v1.2s") OP(name##_4s, #name " v2.4s, v0.4s, v1.4s")                            \
    OP(name##_2d, #name " v2.2d, v0.2d, v1.2d") OP(name##_d, #name " d2, d0, d1")
#define REGSCALAR(name) OP(name##_b, #name " b2, b0, b1") OP(name##_h, #name " h2, h0, h1") OP(name##_s, #name " s2, s0, s1")
REG3(sqrshl) REG3(uqrshl) REG3(sqshl) REG3(uqshl) REG3(srshl) REG3(urshl)
REGSCALAR(sqrshl) REGSCALAR(uqrshl) REGSCALAR(sqshl) REGSCALAR(uqshl)

// Narrowing by immediate: <op>_<narrow esize>_<shift>[_2 | _s (scalar)]
#define NARROWV(name)                                                                                                  \
    OP(name##_8_1, #name " v2.8b, v0.8h, #1") OP(name##_8_5, #name " v2.8b, v0.8h, #5")                                \
    OP(name##_8_8, #name " v2.8b, v0.8h, #8") OP(name##_8_5_2, #name "2 v2.16b, v0.8h, #5")                            \
    OP(name##_16_1, #name " v2.4h, v0.4s, #1") OP(name##_16_9, #name " v2.4h, v0.4s, #9")                              \
    OP(name##_16_16, #name " v2.4h, v0.4s, #16") OP(name##_16_9_2, #name "2 v2.8h, v0.4s, #9")                         \
    OP(name##_32_1, #name " v2.2s, v0.2d, #1") OP(name##_32_17, #name " v2.2s, v0.2d, #17")                            \
    OP(name##_32_32, #name " v2.2s, v0.2d, #32") OP(name##_32_17_2, #name "2 v2.4s, v0.2d, #17")
#define NARROWS(name)                                                                                                  \
    OP(name##_8_3_s, #name " b2, h0, #3") OP(name##_8_8_s, #name " b2, h0, #8")                                        \
    OP(name##_16_7_s, #name " h2, s0, #7") OP(name##_16_16_s, #name " h2, s0, #16")                                    \
    OP(name##_32_1_s, #name " s2, d0, #1") OP(name##_32_32_s, #name " s2, d0, #32")
NARROWV(sqrshrn) NARROWV(sqrshrun) NARROWV(uqrshrn) NARROWV(sqshrn) NARROWV(sqshrun) NARROWV(uqshrn) NARROWV(rshrn)
NARROWS(sqrshrn) NARROWS(sqrshrun) NARROWS(uqrshrn) NARROWS(sqshrn) NARROWS(sqshrun) NARROWS(uqshrn)

enum { S = 1, U = 0 };
enum { NONE, SAT_S, SAT_U };  // result range: wrap, signed, unsigned
typedef struct {
    const char *name;
    Fn fn;
    int esize, lanes;  // destination element size; lanes written (the rest of the register is zeroed or, "2", kept)
    int in_signed, round, sat;
    int shift;  // > 0: narrowing right shift by this immediate (source elements are 2 * esize); 0: shift by register
    int part;   // narrowing "2": writes the upper half
} Op;

static uint64_t get(const V *v, int esize, int i) {
    uint64_t x = 0;
    memcpy(&x, v->b + i * esize / 8, esize / 8);
    return x;
}
static void put(V *v, int esize, int i, uint64_t x) { memcpy(v->b + i * esize / 8, &x, esize / 8); }
static i128 ext(uint64_t x, int esize, int sgn) {
    if (esize < 64) x &= (1ull << esize) - 1;
    if (sgn && esize < 64 && (x >> (esize - 1) & 1)) return (i128)x - ((i128)1 << esize);
    if (sgn && esize == 64) return (i128)(int64_t)x;
    return (i128)x;
}
// Arm's shift_by_register / ShiftRightNarrow with unbounded integers (a left shift by esize or more saturates any
// nonzero value; a right shift beyond esize + 1 gives the same result as esize + 1).
static i128 shift_value(i128 e, int esize, int sh, int round) {
    if (sh >= esize) return e == 0 ? 0 : e > 0 ? (i128)1 << 100 : -((i128)1 << 100);
    if (sh >= 0) return e << sh;
    int n = -sh > esize + 1 ? esize + 1 : -sh;
    return (e + (round ? (i128)1 << (n - 1) : 0)) >> n;
}
static uint64_t clamp(i128 r, int esize, int sat, int *qc) {
    i128 lo = 0, hi = 0;
    if (sat == SAT_S) lo = -((i128)1 << (esize - 1)), hi = ((i128)1 << (esize - 1)) - 1;
    if (sat == SAT_U) lo = 0, hi = ((i128)1 << esize) - 1;
    if (sat != NONE && r < lo) r = lo, *qc = 1;
    if (sat != NONE && r > hi) r = hi, *qc = 1;
    return (uint64_t)r;
}
static uint64_t ref(const Op *o, const V *n, const V *m, const V *d0, V *out) {
    int qc = 0;
    memset(out, 0, sizeof *out);
    if (o->part) memcpy(out->b, d0->b, 8);
    for (int i = 0; i < o->lanes; i++) {
        uint64_t r;
        if (o->shift == 0) {
            i128 e = ext(get(n, o->esize, i), o->esize, o->in_signed);
            int sh = (int8_t)get(m, o->esize, i);
            r = clamp(shift_value(e, o->esize, sh, o->round), o->esize, o->sat, &qc);
        } else {
            i128 e = ext(get(n, 2 * o->esize, i), 2 * o->esize, o->in_signed);
            r = clamp(shift_value(e, 2 * o->esize, -o->shift, o->round), o->esize, o->sat, &qc);
        }
        put(out, o->esize, i + (o->part ? o->lanes : 0), r);
    }
    return qc;
}

#define R(nm, e, l, sg, rn, st) {#nm, nm, e, l, sg, rn, st, 0, 0}
#define REGOPS(nm, sg, rn, st)                                                                                         \
    R(nm##_8b, 8, 8, sg, rn, st), R(nm##_16b, 8, 16, sg, rn, st), R(nm##_4h, 16, 4, sg, rn, st),                       \
    R(nm##_8h, 16, 8, sg, rn, st), R(nm##_2s, 32, 2, sg, rn, st), R(nm##_4s, 32, 4, sg, rn, st),                       \
    R(nm##_2d, 64, 2, sg, rn, st), R(nm##_d, 64, 1, sg, rn, st)
#define REGSC(nm, sg, rn, st) R(nm##_b, 8, 1, sg, rn, st), R(nm##_h, 16, 1, sg, rn, st), R(nm##_s, 32, 1, sg, rn, st)
#define N(nm, e, l, sh, sg, rn, st, p) {#nm, nm, e, l, sg, rn, st, sh, p}
#define NARROWOPS(nm, sg, rn, st)                                                                                      \
    N(nm##_8_1, 8, 8, 1, sg, rn, st, 0), N(nm##_8_5, 8, 8, 5, sg, rn, st, 0), N(nm##_8_8, 8, 8, 8, sg, rn, st, 0),     \
    N(nm##_8_5_2, 8, 8, 5, sg, rn, st, 1), N(nm##_16_1, 16, 4, 1, sg, rn, st, 0),                                      \
    N(nm##_16_9, 16, 4, 9, sg, rn, st, 0), N(nm##_16_16, 16, 4, 16, sg, rn, st, 0),                                    \
    N(nm##_16_9_2, 16, 4, 9, sg, rn, st, 1), N(nm##_32_1, 32, 2, 1, sg, rn, st, 0),                                    \
    N(nm##_32_17, 32, 2, 17, sg, rn, st, 0), N(nm##_32_32, 32, 2, 32, sg, rn, st, 0),                                  \
    N(nm##_32_17_2, 32, 2, 17, sg, rn, st, 1)
#define NARROWSC(nm, sg, rn, st)                                                                                       \
    N(nm##_8_3_s, 8, 1, 3, sg, rn, st, 0), N(nm##_8_8_s, 8, 1, 8, sg, rn, st, 0),                                      \
    N(nm##_16_7_s, 16, 1, 7, sg, rn, st, 0), N(nm##_16_16_s, 16, 1, 16, sg, rn, st, 0),                                \
    N(nm##_32_1_s, 32, 1, 1, sg, rn, st, 0), N(nm##_32_32_s, 32, 1, 32, sg, rn, st, 0)

static const Op ops[] = {
    REGOPS(sqrshl, S, 1, SAT_S), REGOPS(uqrshl, U, 1, SAT_U), REGOPS(sqshl, S, 0, SAT_S), REGOPS(uqshl, U, 0, SAT_U),
    REGOPS(srshl, S, 1, NONE),   REGOPS(urshl, U, 1, NONE),   REGSC(sqrshl, S, 1, SAT_S), REGSC(uqrshl, U, 1, SAT_U),
    REGSC(sqshl, S, 0, SAT_S),   REGSC(uqshl, U, 0, SAT_U),
    NARROWOPS(sqrshrn, S, 1, SAT_S), NARROWOPS(sqrshrun, S, 1, SAT_U), NARROWOPS(uqrshrn, U, 1, SAT_U),
    NARROWOPS(sqshrn, S, 0, SAT_S),  NARROWOPS(sqshrun, S, 0, SAT_U),  NARROWOPS(uqshrn, U, 0, SAT_U),
    NARROWOPS(rshrn, U, 1, NONE),
    NARROWSC(sqrshrn, S, 1, SAT_S),  NARROWSC(sqrshrun, S, 1, SAT_U),  NARROWSC(uqrshrn, U, 1, SAT_U),
    NARROWSC(sqshrn, S, 0, SAT_S),   NARROWSC(sqshrun, S, 0, SAT_U),   NARROWSC(uqshrn, U, 0, SAT_U),
};

static uint64_t rng = 0x9e3779b97f4a7c15ull;
static uint64_t rnd(void) { rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17; return rng; }
// Edge values of an element of `bits`: 0, +-1, 2, min, max, min + 1, max - 1, 0x55.., 0xaa.., a power of two
static uint64_t edge(int bits, int k) {
    uint64_t mask = bits == 64 ? ~0ull : (1ull << bits) - 1, top = 1ull << (bits - 1);
    const uint64_t v[] = {0, 1, mask, 2, top, top - 1, top + 1, top - 2, 0x5555555555555555ull, 0xaaaaaaaaaaaaaaaaull,
                          1ull << (bits / 2), mask - 1, 3, top >> 1};
    return (k < 14 ? v[k] : rnd()) & mask;
}

int main(void) {
    for (size_t k = 0; k < sizeof ops / sizeof *ops; k++) {
        const Op *o = &ops[k];
        int src = o->shift ? 2 * o->esize : o->esize, lanes = o->shift ? 128 / src : o->lanes;
        int bad = 0;
        uint64_t h = 1469598103934665603ull;
        for (int it = 0; it < 4000; it++) {
            V n, m, d, d0, want;
            for (int i = 0; i < 16; i++) n.b[i] = (uint8_t)rnd(), m.b[i] = (uint8_t)rnd(), d0.b[i] = (uint8_t)rnd();
            for (int i = 0; i < lanes; i++) {
                put(&n, src, i, edge(src, (it + i) % 20));
                // shift bytes: a sweep of -128..127 on part of the iterations, small shifts around esize on the rest
                int sh = it < 1024 ? (it * 7 + i * 31) & 0xff : (int)(rnd() % (2 * o->esize + 5)) - o->esize - 2;
                put(&m, o->esize, i, (rnd() << 8) | (uint8_t)sh);
            }
            d = d0;
            uint64_t fpsr;
            o->fn(&d, &n, &m, &fpsr);
            int qc = (int)(fpsr >> 27 & 1), wqc = (int)ref(o, &n, &m, &d0, &want);
            if (memcmp(&d, &want, 16) || qc != wqc) {
                if (!bad++) {
                    printf("# %s n %016llx%016llx m %016llx%016llx: %016llx%016llx qc %d, want %016llx%016llx qc %d\n",
                           o->name, (unsigned long long)get(&n, 64, 1), (unsigned long long)get(&n, 64, 0),
                           (unsigned long long)get(&m, 64, 1), (unsigned long long)get(&m, 64, 0),
                           (unsigned long long)get(&d, 64, 1), (unsigned long long)get(&d, 64, 0), qc,
                           (unsigned long long)get(&want, 64, 1), (unsigned long long)get(&want, 64, 0), wqc);
                }
            }
            for (int i = 0; i < 16; i++) h = (h ^ d.b[i]) * 1099511628211ull;
            h = (h ^ (uint64_t)qc) * 1099511628211ull;
        }
        printf("%s %d %016llx\n", o->name, bad, (unsigned long long)h);
    }
    return 0;
}
