/*
 * Golden-vector runner for A32 instruction semantics. Built as a static
 * ARMv5TE executable and run under qemu-arm -cpu arm926 by gen.py.
 *
 * stdin:  records { u32 word; struct state in; u8 memory[MEMORY_SIZE]; }
 * stdout: records { u32 signal; struct state out; u8 memory[MEMORY_SIZE]; }
 *
 * The memory window is mapped at MEMORY_BASE; signal is 0 when the
 * instruction completed, otherwise the signal it raised (the state is then
 * meaningless).
 */
#include <setjmp.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <sys/syscall.h>

#define CODE_BASE 0x00a00000u
#define MEMORY_BASE 0x00b00000u
#define MEMORY_SIZE 512u

struct state {
    uint32_t r[15];
    uint32_t cpsr;
};

struct input {
    uint32_t word;
    struct state state;
    uint8_t memory[MEMORY_SIZE];
};

struct output {
    uint32_t signal;
    struct state state;
    uint8_t memory[MEMORY_SIZE];
};

extern void run_case(const struct state *in, struct state *out);
extern char tramp_start[], tramp_end[], tramp_slot[];

static sigjmp_buf recover;
static volatile sig_atomic_t raised;

static void on_fault(int signal)
{
    raised = signal;
    siglongjmp(recover, 1);
}

static int read_full(void *buffer, size_t size)
{
    size_t done = 0;
    while (done < size) {
        ssize_t got = read(0, (char *)buffer + done, size - done);
        if (got <= 0)
            return done == 0 ? 0 : -1;
        done += (size_t)got;
    }
    return 1;
}

int main(void)
{
    static char alternate[16384];
    stack_t stack = { .ss_sp = alternate, .ss_size = sizeof(alternate), .ss_flags = 0 };
    struct sigaction action;
    struct input in;
    struct output out;
    uint32_t *slot;
    void *code = mmap((void *)CODE_BASE, 4096, PROT_READ | PROT_WRITE | PROT_EXEC,
                      MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
    void *memory = mmap((void *)MEMORY_BASE, 4096, PROT_READ | PROT_WRITE,
                        MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);

    if (code != (void *)CODE_BASE || memory != (void *)MEMORY_BASE) {
        fprintf(stderr, "runner: fixed mappings failed\n");
        return 2;
    }
    memcpy(code, tramp_start, (size_t)(tramp_end - tramp_start));
    slot = (uint32_t *)((char *)code + (tramp_slot - tramp_start));

    sigaltstack(&stack, NULL);
    memset(&action, 0, sizeof(action));
    action.sa_handler = on_fault;
    action.sa_flags = SA_ONSTACK | SA_NODEFER;
    sigaction(SIGSEGV, &action, NULL);
    sigaction(SIGBUS, &action, NULL);
    sigaction(SIGILL, &action, NULL);

    for (;;) {
        int status = read_full(&in, sizeof(in));
        if (status == 0)
            return 0;
        if (status < 0) {
            fprintf(stderr, "runner: truncated input\n");
            return 2;
        }
        *slot = in.word;
        syscall(0xf0002, (long)code, (long)code + 4096, 0); /* ARM cacheflush */
        memcpy(memory, in.memory, MEMORY_SIZE);
        memset(&out, 0, sizeof(out));
        raised = 0;
        if (sigsetjmp(recover, 1) == 0)
            run_case(&in.state, &out.state);
        out.signal = (uint32_t)raised;
        memcpy(out.memory, memory, MEMORY_SIZE);
        if (fwrite(&out, sizeof(out), 1, stdout) != 1)
            return 2;
    }
}
