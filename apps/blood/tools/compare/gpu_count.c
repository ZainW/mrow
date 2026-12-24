// Stands in for libwgpu_native and passes every call on to the library $GPU_COUNT_REAL names, adding
// up in the file $GPU_COUNT_OUT what each took: calls, then instructions and cycles of this thread
// outside the kernel (the driver's too), page faults and nanoseconds. tools/compare/gpu.py makes `gpu_calls.h`, one CALL or
// CALL_VOID for each function, builds this and reads the file.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <linux/perf_event.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#include "webgpu/wgpu.h"

typedef struct { _Atomic uint64_t calls, instructions, cycles, faults, ns; } Row;
typedef struct { uint64_t instructions, cycles, faults, ns; } Now;
static Row *rows;
static void *real;

static __thread int counter = -1;
static __thread int depth;

static int counts(uint32_t type, uint64_t config, int group) {
    struct perf_event_attr a = { .type = type, .size = sizeof a, .config = config, .read_format = PERF_FORMAT_GROUP, .exclude_kernel = 1, .exclude_hv = 1 };
    int fd = (int)syscall(SYS_perf_event_open, &a, 0, -1, group, PERF_FLAG_FD_CLOEXEC);
    if (fd < 0) { perror("gpu_count: perf_event_open"); abort(); }
    return fd;
}

static Now now(void) {
    if (counter == -1) {
        counter = counts(PERF_TYPE_HARDWARE, PERF_COUNT_HW_INSTRUCTIONS, -1);
        counts(PERF_TYPE_HARDWARE, PERF_COUNT_HW_CPU_CYCLES, counter);
        counts(PERF_TYPE_SOFTWARE, PERF_COUNT_SW_PAGE_FAULTS, counter);
    }
    uint64_t n[4];
    if (read(counter, n, sizeof n) != sizeof n || n[0] != 3) abort();
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (Now){ n[1], n[2], n[3], (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec };
}

__attribute__((constructor)) static void begin(void) {
    const char *lib = getenv("GPU_COUNT_REAL"), *out = getenv("GPU_COUNT_OUT");
    if (!lib || !out) { fputs("gpu_count: GPU_COUNT_REAL and GPU_COUNT_OUT must be set\n", stderr); abort(); }
    real = dlopen(lib, RTLD_NOW | RTLD_LOCAL);
    if (!real) { fprintf(stderr, "gpu_count: %s\n", dlerror()); abort(); }
    int fd = open(out, O_RDWR | O_CREAT, 0600);
    if (fd < 0 || ftruncate(fd, 4096) != 0) { perror("gpu_count"); abort(); }
    rows = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (rows == MAP_FAILED) { perror("gpu_count"); abort(); }
    close(fd);
}

static void *find(const char *name) {
    void *f = dlsym(real, name);
    if (!f) { fprintf(stderr, "gpu_count: no %s\n", name); abort(); }
    return f;
}

static void add(int i, Now a) {
    Now b = now();
    // A call made from a callback is part of the one that called back.
    if (--depth) return;
    atomic_fetch_add(&rows[i].calls, 1);
    atomic_fetch_add(&rows[i].instructions, b.instructions - a.instructions);
    atomic_fetch_add(&rows[i].cycles, b.cycles - a.cycles);
    atomic_fetch_add(&rows[i].faults, b.faults - a.faults);
    atomic_fetch_add(&rows[i].ns, b.ns - a.ns);
}

#define CALL(i, ret, name, params, args) \
    ret name params { \
        static _Atomic(void *) f; \
        void *g = atomic_load(&f); \
        if (!g) atomic_store(&f, g = find(#name)); \
        depth++; \
        Now a = now(); \
        ret r = ((ret (*) params)g) args; \
        add(i, a); \
        return r; \
    }
#define CALL_VOID(i, name, params, args) \
    void name params { \
        static _Atomic(void *) f; \
        void *g = atomic_load(&f); \
        if (!g) atomic_store(&f, g = find(#name)); \
        depth++; \
        Now a = now(); \
        ((void (*) params)g) args; \
        add(i, a); \
    }
#include "gpu_calls.h"
