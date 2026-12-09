// x86Sim (GitHub issue #231): thread_get_state of threads that are NOT suspended, as an incremental conservative GC
// does it. Boehm GC (Unity's IL2CPP, incremental mode) marks a little at a time while the other threads run: its
// GC_push_all_stacks reads every thread's registers with thread_get_state, without thread_suspend, to find the stack
// range to scan (the stop-the-world mark at the end of the cycle rescans them). XNU answers at once with the thread's
// current registers. libarm64jit waited up to ~0.5 s per thread for a suspension that was never asked for, with the
// GC's lock held: with ~120 threads every increment took a minute and the game stood still (main thread in GC_lock).
// Threads read: one spinning in guest code, one blocked in a mach trap (semaphore_wait), one in pthread_cond_wait.
// Each is read ROUNDS times while it runs; every answer must come fast and its sp must be in that thread's stack.
// Then the same threads suspended and resumed (the stop-the-world path) to check that one still answers.
// Usage: getstaterun.sim [rounds=50]. Prints "getstaterun: ok" and exits 0 when nothing went wrong.
// Built on Linux like the other probes (build/mac-build-arm64-tests.sh); run: tests/arm64/run.sh getstaterun.sim
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static volatile int g_stop;
static semaphore_t g_sem;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_cv = PTHREAD_COND_INITIALIZER;

struct Worker { const char *name; pthread_t th; mach_port_t port; unsigned long lo, hi; volatile int ready; };

static void here(struct Worker *w) {
    w->port = pthread_mach_thread_np(pthread_self());
    w->hi = (unsigned long)pthread_get_stackaddr_np(pthread_self());
    w->lo = w->hi - pthread_get_stacksize_np(pthread_self());
    w->ready = 1;
}
static void *spin(void *a) {
    here(a);
    volatile unsigned long x = 1;
    while (!g_stop) x = x * 6364136223846793005ul + 1442695040888963407ul;
    return NULL;
}
static void *waiter(void *a) {
    here(a);
    while (!g_stop) semaphore_wait(g_sem);
    return NULL;
}
static void *condvar(void *a) {
    here(a);
    pthread_mutex_lock(&g_mu);
    while (!g_stop) pthread_cond_wait(&g_cv, &g_mu);
    pthread_mutex_unlock(&g_mu);
    return NULL;
}

static double ms_since(uint64_t t0) {
    static mach_timebase_info_data_t tb;
    if (!tb.denom) mach_timebase_info(&tb);
    return (double)(mach_absolute_time() - t0) * tb.numer / tb.denom / 1e6;
}

// one thread_get_state; false when it failed or its sp is not in the thread's stack
static int read_sp(struct Worker *w, double *ms) {
    arm_thread_state64_t st;
    mach_msg_type_number_t n = ARM_THREAD_STATE64_COUNT;
    uint64_t t0 = mach_absolute_time();
    kern_return_t kr = thread_get_state(w->port, ARM_THREAD_STATE64, (thread_state_t)&st, &n);
    *ms = ms_since(t0);
    unsigned long sp = arm_thread_state64_get_sp(st);
    if (kr != KERN_SUCCESS) { printf("getstaterun: %s: thread_get_state %d\n", w->name, kr); return 0; }
    if (sp < w->lo || sp > w->hi) { printf("getstaterun: %s: sp %#lx not in its stack %#lx-%#lx\n", w->name, sp, w->lo, w->hi); return 0; }
    return 1;
}

int main(int argc, char **argv) {
    int rounds = argc > 1 ? atoi(argv[1]) : 50, bad = 0;
    semaphore_create(mach_task_self(), &g_sem, SYNC_POLICY_FIFO, 0);
    struct Worker ws[] = {{"spin"}, {"waiter"}, {"condvar"}};
    void *(*fns[])(void *) = {spin, waiter, condvar};
    for (int k = 0; k < 3; k++) pthread_create(&ws[k].th, NULL, fns[k], &ws[k]);
    for (int k = 0; k < 3; k++) while (!ws[k].ready) usleep(1000);
    usleep(50000);  // the waiters are in their waits
    for (int k = 0; k < 3; k++) {
        double worst = 0, sum = 0, ms;
        for (int r = 0; r < rounds; r++) {
            bad += !read_sp(&ws[k], &ms);
            sum += ms; if (ms > worst) worst = ms;
        }
        // XNU: microseconds. The unfixed translator: ~200-500 ms per call. 20 ms leaves room for a loaded host.
        printf("getstaterun: running %-7s %d reads, %.3f ms average, %.3f ms worst\n", ws[k].name, rounds, sum / rounds, worst);
        if (sum / rounds > 20) { printf("getstaterun: %s: thread_get_state of a running thread too slow\n", ws[k].name); bad++; }
    }
    for (int k = 0; k < 3; k++) {  // stop the world, as the final mark does
        double ms;
        if (thread_suspend(ws[k].port) != KERN_SUCCESS) { printf("getstaterun: %s: thread_suspend failed\n", ws[k].name); bad++; continue; }
        bad += !read_sp(&ws[k], &ms);
        printf("getstaterun: suspended %-7s %.3f ms\n", ws[k].name, ms);
        thread_resume(ws[k].port);
    }
    g_stop = 1;
    semaphore_signal_all(g_sem);
    pthread_mutex_lock(&g_mu); pthread_cond_broadcast(&g_cv); pthread_mutex_unlock(&g_mu);
    for (int k = 0; k < 3; k++) pthread_join(ws[k].th, NULL);
    printf("getstaterun: %s\n", bad ? "FAILED" : "ok");
    return bad ? 1 : 0;
}
