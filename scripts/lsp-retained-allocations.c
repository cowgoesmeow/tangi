// Linux/glibc opt-in retained-allocation attribution; never linked into Tangi.
#define _GNU_SOURCE
#include <execinfo.h>
#include <fcntl.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);
extern void *__libc_memalign(size_t, size_t);
extern void __libc_free(void *);
#define SLOTS (1u << 20)
#define STACKS (1u << 16)
#define DEPTH 12
struct allocation { void *pointer; size_t bytes; unsigned stack; };
struct stack { void *frames[DEPTH]; unsigned depth; size_t bytes, count; };
static struct allocation allocations[SLOTS];
static struct stack stacks[STACKS];
static atomic_flag lock = ATOMIC_FLAG_INIT;
static _Thread_local int entered __attribute__((tls_model("initial-exec")));
static volatile sig_atomic_t requested;
static unsigned snapshot, dropped;
static const char *output;
static void acquire(void) { while (atomic_flag_test_and_set(&lock)) {} }
static void release(void) { atomic_flag_clear(&lock); }
static void request(int signal) { (void)signal; requested = 1; }
__attribute__((constructor)) static void initialize(void) {
    output = getenv("TANGI_ALLOC_OUTPUT");
    struct sigaction action = {0};
    action.sa_handler = request;
    sigemptyset(&action.sa_mask);
    sigaction(SIGUSR1, &action, NULL);
}
static unsigned hash_pointer(void *p) { return ((uintptr_t)p >> 4) & (SLOTS - 1); }
static void forget(void *pointer) {
    if (!pointer) return;
    unsigned slot = hash_pointer(pointer);
    for (unsigned attempt = 0; attempt < SLOTS && allocations[slot].pointer; attempt++) {
        if (allocations[slot].pointer == pointer) {
            struct stack *stack = &stacks[allocations[slot].stack];
            stack->bytes -= allocations[slot].bytes;
            stack->count--;
            allocations[slot].pointer = (void *)1;
            return;
        }
        slot = (slot + 1) & (SLOTS - 1);
    }
}
static void remember(void *pointer, size_t bytes) {
    if (!pointer) return;
    void *frames[DEPTH];
    unsigned depth = backtrace(frames, DEPTH), bucket = 0;
    for (unsigned i = 0; i < depth; i++) bucket = bucket * 33 + ((uintptr_t)frames[i] >> 4);
    bucket &= STACKS - 1;
    for (unsigned attempt = 0; attempt < STACKS; attempt++, bucket = (bucket + 1) & (STACKS - 1)) {
        if (!stacks[bucket].depth) {
            stacks[bucket].depth = depth;
            memcpy(stacks[bucket].frames, frames, depth * sizeof(void *));
            break;
        }
        if (stacks[bucket].depth == depth && !memcmp(stacks[bucket].frames, frames, depth * sizeof(void *))) break;
        if (attempt + 1 == STACKS) { dropped++; return; }
    }
    unsigned slot = hash_pointer(pointer);
    for (unsigned attempt = 0; attempt < SLOTS; attempt++, slot = (slot + 1) & (SLOTS - 1)) {
        if (!allocations[slot].pointer || allocations[slot].pointer == (void *)1) {
            allocations[slot] = (struct allocation){pointer, bytes, bucket};
            stacks[bucket].bytes += bytes;
            stacks[bucket].count++;
            return;
        }
    }
    dropped++;
}
static void dump(void) {
    if (!requested || !output) return;
    requested = 0;
    char path[4096];
    snprintf(path, sizeof(path), "%s.%u", output, snapshot++);
    FILE *file = fopen(path, "w");
    if (!file) return;
    fprintf(file, "dropped %u\n", dropped);
    for (unsigned i = 0; i < STACKS; i++) {
        if (!stacks[i].count) continue;
        fprintf(file, "%zu %zu", stacks[i].bytes, stacks[i].count);
        for (unsigned j = 0; j < stacks[i].depth; j++) fprintf(file, " %p", stacks[i].frames[j]);
        fputc('\n', file);
    }
    fclose(file);
}
void *malloc(size_t bytes) {
    void *pointer = __libc_malloc(bytes);
    if (!entered) { entered = 1; acquire(); remember(pointer, bytes); dump(); release(); entered = 0; }
    return pointer;
}
void *calloc(size_t count, size_t bytes) {
    void *pointer = __libc_calloc(count, bytes);
    if (!entered) { entered = 1; acquire(); remember(pointer, count * bytes); dump(); release(); entered = 0; }
    return pointer;
}
void free(void *pointer) {
    if (!pointer) return;
    if (!entered) { entered = 1; acquire(); forget(pointer); release(); entered = 0; }
    __libc_free(pointer);
}
void *realloc(void *old, size_t bytes) {
    if (entered) return __libc_realloc(old, bytes);
    entered = 1;
    acquire();
    void *pointer = __libc_realloc(old, bytes);
    if (pointer || !bytes) forget(old);
    if (pointer) remember(pointer, bytes);
    dump(); release(); entered = 0;
    return pointer;
}
void *aligned_alloc(size_t alignment, size_t bytes) {
    void *pointer = __libc_memalign(alignment, bytes);
    if (!entered) { entered = 1; acquire(); remember(pointer, bytes); dump(); release(); entered = 0; }
    return pointer;
}
int posix_memalign(void **result, size_t alignment, size_t bytes) {
    if (alignment < sizeof(void *) || alignment % sizeof(void *) || (alignment & (alignment - 1))) return 22;
    void *pointer = aligned_alloc(alignment, bytes);
    if (!pointer) return 12;
    *result = pointer;
    return 0;
}
