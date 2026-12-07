/* The record modpost generates for every module (<module>.mod.c). */
#include "mock_kernel.h"

MODULE_INFO(vermagic, "4.4.0 mod_unload ARMv5 p2v8 ");
MODULE_INFO(depends, "");

extern int init_module(void);
extern void cleanup_module(void);

struct module __this_module __attribute__((section(".gnu.linkonce.this_module"))) = {
    .name = "demo_platform",
    .init = init_module,
    .exit = cleanup_module,
};
