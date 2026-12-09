// x86Sim (GitHub issue #231): a stop-the-world collector as a game engine's conservative GC does it, over many threads.
// Every GC_INTERVAL ms the collector takes task_threads(), thread_suspend()s every other thread, reads each one's
// registers (thread_get_state ARM_THREAD_STATE64, or ARM_UNIFIED_THREAD_STATE every other round) and scans its stack
// from the sp it got to the stack's top (a conservative scan: a wrong sp faults or reads another thread's memory),
// then thread_resume()s them all. Meanwhile the workers do what a game's threads do:
//   0 spin      pure translated code, a checksum kept in registers (checked against a second run)
//   1 mixed     translated code with system calls and mach calls between
//   2 waiter    semaphore_timedwait (a mach trap: parked in native code)
//   3 condvar   pthread_cond_timedwait (libpthread's native code)
//   4 callback  qsort with a guest comparator (native code calling back into guest code), result checked
//   5 dyld      dlopen + dlsym + dladdr + dlclose of gcsuspend-lib.dylib (next to the executable: really mapped and
//               unmapped, as a game's plugins) and of a loaded library (dyld_sim's loader scans), malloc / free
//   6 churn     short-lived threads, created and joined in a loop (a job system's / thread pool's): suspended while
//               they start and while they exit
// Each worker checks its own results; a wrong one (a register changed while it was suspended) is a failure, and so
// is a worker that stops making progress, a fault (the SIGSEGV / SIGBUS handler reports it and exits 3), or a
// collection that never finishes (a watchdog reports what everyone was doing and exits 4). Before #231's fixes the
// churn threads hung the collector in thread_suspend within seconds (a suspension of an exiting thread was never
// acknowledged: libarm64jit's signals.cpp susp_thread_fini, darlingserver's thread_wait).
// Known limit: every park of a thread adds one reference to its port's send right in the task (Darling), so after
// ~6000 collections a thread's own mach_thread_self() answers MACH_PORT_NULL ("mixed" workers); the defaults stay
// well below. -DREFS prints the references of the first workers' ports with the progress lines.
// Usage: gcsuspend.sim [seconds=15] [threads=14] [gc_interval_ms=2] [kinds=0x7f: a bit per worker kind; 0: no GC]
// (gcsuspend-lib.dylib next to it). Prints "gcsuspend: N collections, ..." and exits 0 when nothing went wrong.
// Built on Linux like the other probes (build/mac-build-arm64-tests.sh); run: tests/arm64/run.sh gcsuspend.sim
#include <dlfcn.h>
#include <mach/mach.h>
#include <pthread.h>
#include <semaphore.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#define MAXT 512
struct worker {
    pthread_t th;
    _Atomic(mach_port_t) port;
    uintptr_t stack_lo, stack_hi;
    _Atomic unsigned long progress;
    int kind;
    _Atomic int phase;               // where it is (the watchdog's report)
    _Atomic(mach_port_t) child;      // churn: the thread it is waiting for
};
static struct worker w[MAXT];
static int nthreads;
static _Atomic int stop;
static _Atomic unsigned long wrong;
static _Atomic int wrong_logged;
static const char *kinds[] = {"spin", "mixed", "waiter", "condvar", "callback", "dyld", "churn"};
#define NKINDS 7
static char libpath[1024];
// the collector's step (the watchdog's report): 1 task_threads, 2 thread_suspend, 3 thread_get_state, 4 thread_resume
static _Atomic int gc_phase;
static _Atomic(mach_port_t) gc_port;
static _Atomic unsigned long gc_count;
static _Atomic(mach_port_t) wd_port;

static double now(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec + ts.tv_nsec / 1e9;
}

static void bad(int i, const char *what, unsigned long a, unsigned long b) {
    atomic_fetch_add(&wrong, 1);
    if (atomic_fetch_add(&wrong_logged, 1) < 10)
        printf("gcsuspend: WRONG worker %d (%s): %s %#lx != %#lx\n", i, kinds[w[i].kind], what, a, b);
}

static void on_fault(int sig, siginfo_t *si, void *ucv) {
    ucontext_t *uc = ucv;
    char line[256];
    int n = snprintf(line, sizeof line, "gcsuspend: FAULT signal %d code %d addr %p pc %#llx sp %#llx\n", sig, si->si_code,
                     si->si_addr, (unsigned long long)uc->uc_mcontext->__ss.__pc, (unsigned long long)uc->uc_mcontext->__ss.__sp);
    write(1, line, n);
    _exit(3);
}

// the same chain of dependent arithmetic twice: equal unless a register changed under the thread
static __attribute__((noinline)) unsigned long chain(unsigned long x, int n) {
    unsigned long a = x, b = x ^ 0x5555, c = x + 7, d = ~x;
    for (int k = 0; k < n; k++) {
        a = a * 6364136223846793005ul + 1442695040888963407ul;
        b ^= a >> 7; c += b * 3; d = (d << 5 | d >> 59) ^ c;
    }
    return a ^ b ^ c ^ d;
}

static int cmp_long(const void *x, const void *y) {
    long a = *(const long *)x, b = *(const long *)y;
    return a < b ? -1 : a > b;
}

static void *churn(void *arg) {
    *(unsigned long *)arg = chain(0x231, 200);
    return NULL;
}

// No collection for 10 s: what the collector and every worker were doing, then exit 4 (a hang, not a timeout)
static void *watchdog(void *arg) {
    wd_port = mach_thread_self();
    unsigned long last = 0;
    for (int quiet = 0;; sleep(1)) {
        unsigned long c = atomic_load(&gc_count);
        quiet = c == last ? quiet + 1 : 0;
        last = c;
        if (quiet < 10) continue;
        printf("gcsuspend: HANG: no collection for 10 s (%lu so far); collector in step %d on thread %#x\n", c, gc_phase, gc_port);
        for (int i = 0; i < nthreads; i++)
            printf("gcsuspend:   worker %d (%s) port %#x phase %d child %#x progress %lu\n", i, kinds[w[i].kind], w[i].port,
                   w[i].phase, w[i].child, (unsigned long)w[i].progress);
#ifdef WD_LINGER
        sleep(WD_LINGER);  // time to attach a debugger
#endif
        _exit(4);
    }
    return arg;
}

static void *worker(void *arg) {
    const int i = (int)(long)arg;
    struct worker *me = &w[i];
    pthread_t self = pthread_self();
    me->stack_hi = (uintptr_t)pthread_get_stackaddr_np(self);
    me->stack_lo = me->stack_hi - pthread_get_stacksize_np(self);
    me->port = mach_thread_self();
    semaphore_t sem;
    semaphore_create(mach_task_self(), &sem, SYNC_POLICY_FIFO, 0);
    pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
    pthread_cond_t cv = PTHREAD_COND_INITIALIZER;
    unsigned long seed = 0x9e3779b97f4a7c15ul * (i + 1);
    while (!atomic_load(&stop)) {
        switch (me->kind) {
        case 0: case 1: {
            seed = seed * 2862933555777941757ul + 3037000493ul;
            unsigned long r1 = chain(seed, 3000), r2 = chain(seed, 3000);
            if (r1 != r2) bad(i, "chain", r1, r2);
            if (me->kind == 1) {
                if (getpid() <= 0) bad(i, "getpid", 0, 1);
                mach_port_t p = mach_thread_self();
                if (p != me->port) bad(i, "mach_thread_self", p, me->port);
                mach_port_deallocate(mach_task_self(), p);
            }
            break;
        }
        case 2: {
            mach_timespec_t ts = {0, 300000};
            semaphore_timedwait(sem, ts);
            break;
        }
        case 3: {
            struct timeval tv;
            gettimeofday(&tv, NULL);
            struct timespec until = {tv.tv_sec, tv.tv_usec * 1000 + 300000};
            if (until.tv_nsec >= 1000000000) { until.tv_sec++; until.tv_nsec -= 1000000000; }
            pthread_mutex_lock(&mu);
            pthread_cond_timedwait(&cv, &mu, &until);
            pthread_mutex_unlock(&mu);
            break;
        }
        case 4: {
            long v[64];
            for (int k = 0; k < 64; k++) v[k] = (long)((seed = seed * 6364136223846793005ul + 1) >> 20);
            qsort(v, 64, sizeof v[0], cmp_long);
            for (int k = 1; k < 64; k++) if (v[k - 1] > v[k]) { bad(i, "qsort order", (unsigned long)v[k - 1], (unsigned long)v[k]); break; }
            break;
        }
        case 5: {
            void *l = dlopen(libpath, RTLD_NOW | RTLD_LOCAL);
            unsigned long (*fn)(unsigned long) = l ? (unsigned long (*)(unsigned long))dlsym(l, "gcsuspend_lib_mix") : NULL;
            if (!fn) bad(i, "dlopen/dlsym gcsuspend-lib", (unsigned long)l, 0);
            else if (fn(seed) != (seed ^ 0x231231231ul) * 3) bad(i, "gcsuspend_lib_mix", fn(seed), (seed ^ 0x231231231ul) * 3);
            if (l) dlclose(l);
            void *h = dlopen("/usr/lib/libz.1.dylib", RTLD_NOW | RTLD_LOCAL);
            void *f = h ? dlsym(h, "zlibVersion") : NULL;
            Dl_info di;
            if (!h || !f) bad(i, "dlopen/dlsym", (unsigned long)h, (unsigned long)f);
            else if (!dladdr(f, &di) || di.dli_saddr != f) bad(i, "dladdr", (unsigned long)di.dli_saddr, (unsigned long)f);
            if (h) dlclose(h);
            void *m = malloc(64 + (seed & 1023));
            memset(m, 0xa5, 64);
            free(m);
            seed = seed * 6364136223846793005ul + 1;
            break;
        }
        case 6: {
            pthread_t c;
            unsigned long r = 0;
            me->phase = 61;
            if (pthread_create(&c, NULL, churn, &r) == 0) {
                me->child = pthread_mach_thread_np(c);
                me->phase = 62;
                pthread_join(c, NULL);
                me->phase = 63;
                if (r != chain(0x231, 200)) bad(i, "churn thread result", r, chain(0x231, 200));
            } else bad(i, "pthread_create", 0, 1);
            break;
        }
        }
        atomic_fetch_add(&me->progress, 1);
    }
    return NULL;
}

static struct worker *by_port(mach_port_t p) {
    for (int i = 0; i < nthreads; i++) if (w[i].port == p) return &w[i];
    return NULL;
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    double secs = argc > 1 ? atof(argv[1]) : 15;
    nthreads = argc > 2 ? atoi(argv[2]) : 14;
    int interval_ms = argc > 3 ? atoi(argv[3]) : 2;
    unsigned kmask = argc > 4 ? (unsigned)strtoul(argv[4], NULL, 0) : 0x7f;
    const int gc = kmask != 0;
    if (!kmask) kmask = 0x7f;
    if (nthreads < 1 || nthreads > MAXT) nthreads = 14;
    snprintf(libpath, sizeof libpath, "%s", argv[0]);
    char *slash = strrchr(libpath, '/');
    snprintf(slash ? slash + 1 : libpath, sizeof libpath - (slash ? slash + 1 - libpath : 0), "gcsuspend-lib.dylib");
    // a game's crash reporter / the GC's own handler: report a fault instead of the default action
    static char altstack[65536];
    stack_t ss = {.ss_sp = altstack, .ss_size = sizeof altstack, .ss_flags = 0};
    sigaltstack(&ss, NULL);
    struct sigaction sa = {0};
    sa.sa_sigaction = on_fault;
    sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
    sigaction(SIGSEGV, &sa, NULL);
    sigaction(SIGBUS, &sa, NULL);

    pthread_attr_t at;
    pthread_attr_init(&at);
    pthread_attr_setstacksize(&at, 256 * 1024);
    for (int i = 0; i < nthreads; i++) {
        int k = i % NKINDS;
        while (!(kmask & (1u << k))) k = (k + 1) % NKINDS;
        w[i].kind = k;
        if (pthread_create(&w[i].th, &at, worker, (void *)(long)i)) { printf("gcsuspend: pthread_create %d failed\n", i); return 2; }
    }
    for (int i = 0; i < nthreads; i++) while (!w[i].port) usleep(1000);
    printf("gcsuspend: %d threads up\n", nthreads);

    pthread_t wd;
    pthread_create(&wd, NULL, watchdog, NULL);
    while (!wd_port) usleep(1000);
    const mach_port_t me = mach_thread_self();
    unsigned long gcs = 0, suspended = 0, states = 0, scanned = 0, errors = 0, stalls = 0, unknown_state = 0;
    double t0 = now(), last = t0, last_check = t0;
    unsigned long seen[MAXT] = {0};
    while (now() - t0 < secs && !atomic_load(&wrong)) {
        if (!gc) { usleep(100000); continue; }
        thread_act_array_t acts;
        mach_msg_type_number_t n = 0;
        gc_phase = 1;
        if (task_threads(mach_task_self(), &acts, &n) != KERN_SUCCESS) { errors++; continue; }
        kern_return_t sk[1024];
        for (unsigned k = 0; k < n && k < 1024; k++) sk[k] = acts[k] == me || acts[k] == wd_port ? KERN_FAILURE : (gc_port = acts[k], gc_phase = 2, thread_suspend(acts[k]));
        for (unsigned k = 0; k < n && k < 1024; k++) {
            if (sk[k] != KERN_SUCCESS) continue;
            suspended++;
            uint64_t pc, sp, x[29], lr, fp;
            kern_return_t kr;
            gc_port = acts[k], gc_phase = 3;
            if (gcs & 1) {
                arm_unified_thread_state_t u;
                mach_msg_type_number_t c = ARM_UNIFIED_THREAD_STATE_COUNT;
                kr = thread_get_state(acts[k], ARM_UNIFIED_THREAD_STATE, (thread_state_t)&u, &c);
                pc = arm_thread_state64_get_pc(u.ts_64); sp = arm_thread_state64_get_sp(u.ts_64);
                lr = arm_thread_state64_get_lr(u.ts_64); fp = arm_thread_state64_get_fp(u.ts_64);
                memcpy(x, u.ts_64.__x, sizeof x);
            } else {
                arm_thread_state64_t s;
                mach_msg_type_number_t c = ARM_THREAD_STATE64_COUNT;
                kr = thread_get_state(acts[k], ARM_THREAD_STATE64, (thread_state_t)&s, &c);
                pc = arm_thread_state64_get_pc(s); sp = arm_thread_state64_get_sp(s);
                lr = arm_thread_state64_get_lr(s); fp = arm_thread_state64_get_fp(s);
                memcpy(x, s.__x, sizeof x);
            }
            struct worker *wk = by_port(acts[k]);
            if (kr != KERN_SUCCESS) {
                // a churn thread that had not run any code of its own yet (still in its start) has no arm64 state to
                // give here: Darling answers for it. Not a worker: a collector that registers its threads never asks.
                if (!wk) { unknown_state++; continue; }
                if (errors++ < 5) printf("gcsuspend: thread_get_state of worker %ld (%s): %d\n", (long)(wk - w), kinds[wk->kind], kr);
                continue;
            }
            states++;
            if (!wk) continue;  // the main thread or a runtime thread: no known stack
            if (sp < wk->stack_lo || sp > wk->stack_hi) {
                if (errors++ < 10)
                    printf("gcsuspend: WRONG state of worker %ld (%s): sp %#llx outside its stack %#lx-%#lx (pc %#llx)\n",
                           (long)(wk - w), kinds[wk->kind], (unsigned long long)sp, (unsigned long)wk->stack_lo, (unsigned long)wk->stack_hi,
                           (unsigned long long)pc);
                continue;
            }
            // the conservative scan: every word from sp (minus the red zone) to the top
            volatile uintptr_t sum = (uintptr_t)pc ^ lr ^ fp;
            for (int r = 0; r < 29; r++) sum ^= x[r];
            for (uintptr_t a = (sp - 128) & ~7ul; a < wk->stack_hi; a += 8) sum += *(volatile uintptr_t *)a;
            scanned++;
        }
        for (unsigned k = 0; k < n && k < 1024; k++)
            if (sk[k] == KERN_SUCCESS && (gc_port = acts[k], gc_phase = 4, thread_resume(acts[k])) != KERN_SUCCESS && by_port(acts[k]) &&
                errors++ < 5)
                printf("gcsuspend: thread_resume of a worker failed\n");
        for (unsigned k = 0; k < n; k++) mach_port_deallocate(mach_task_self(), acts[k]);
        vm_deallocate(mach_task_self(), (vm_address_t)acts, n * sizeof acts[0]);
        gcs++;
        gc_count = gcs;
        gc_phase = 0;
        // every worker must move on (none left suspended / parked for good)
        if (now() - last_check > 3) {
            for (int i = 0; i < nthreads; i++) {
                unsigned long p = atomic_load(&w[i].progress);
                if (p == seen[i] && stalls++ < 5) {
                    struct thread_basic_info bi;
                    mach_msg_type_number_t bc = THREAD_BASIC_INFO_COUNT;
                    thread_info(w[i].port, THREAD_BASIC_INFO, (thread_info_t)&bi, &bc);
                    printf("gcsuspend: STALL worker %d (%s): no progress in 3 s (suspend_count %d run_state %d)\n", i,
                           kinds[w[i].kind], bi.suspend_count, bi.run_state);
                }
                seen[i] = p;
            }
            last_check = now();
            if (stalls) break;
        }
        if (now() - last > 5) {
            last = now();
            printf("gcsuspend: %lu collections (%.0f/s), %lu suspensions, %lu states\n", gcs, gcs / (now() - t0), suspended, states);
#ifdef REFS
            for (int i = 0; i < nthreads && i < 8; i++) {
                mach_port_urefs_t r = 0;
                mach_port_get_refs(mach_task_self(), w[i].port, MACH_PORT_RIGHT_SEND, &r);
                printf("gcsuspend:   refs worker %d (%s) %u\n", i, kinds[w[i].kind], r);
            }
#endif
        }
        usleep(interval_ms * 1000);
    }
    printf("gcsuspend: %lu collections, %lu suspensions, %lu states (%lu of starting threads not given), %lu stacks scanned, %lu errors, "
           "%lu wrong results, %lu stalls\n", gcs, suspended, states, unknown_state, scanned, errors, (unsigned long)atomic_load(&wrong), stalls);
    const int fail = errors || atomic_load(&wrong) || stalls;
    if (fail) _exit(1);
    atomic_store(&stop, 1);
    for (int i = 0; i < nthreads; i++) pthread_join(w[i].th, NULL);
    printf("gcsuspend: ok\n");
    return 0;
}
