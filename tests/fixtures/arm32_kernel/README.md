# ARM32 kernel-module fixtures

`demo_platform.c` is a small platform driver written for these tests. `include/mock_kernel.h` stands in for the kernel headers it needs. `demo_platform.mod.c` is the record `modpost` would generate. The sources are under this repository's license; `MODULE_LICENSE("GPL")` is only module data. No kernel tree is needed.

The driver covers the shapes found in real ARMv5 vendor modules:
- a private structure reached through drvdata and `container_of`;
- MMIO through `readl`/`writel`;
- the CPSR interrupt mask (`mrs`, `orr #0x80`, `msr cpsr_c`);
- an `ioctl` switch dense enough for a jump table (`ldrls pc, [pc, rX, lsl #2]`);
- byte, halfword, signed and doubleword fields;
- a 32×32→64 multiply and 64-bit division through `__aeabi_uldivmod`;
- `.init.text`/`.exit.text`, `.modinfo`, `___ksymtab*`, `.gnu.linkonce.this_module`, and an `of_device_id` table.

| object | toolchain | frames |
| --- | --- | --- |
| `demo_platform-gcc55.ko` | GCC 5.5.0 + GNU Binutils 2.29.1 (Buildroot 2018.02.7, `arm-buildroot-linux-uclibcgnueabi-`) | APCS: `mov ip, sp; push {…, fp, ip, lr, pc}; sub fp, ip, #4` … `ldm sp, {…, fp, sp, pc}` |
| `demo_platform-clang.ko` | Clang/LLD 23.1.5 (`--target=armv5te-unknown-linux-gnueabi`) | AAPCS |

`relocs-gcc55.o` is assembled from `relocs.S` by the same GCC 5.5 with `-march=armv7-a`, which `movw`/`movt` need. It holds one site for each Arm relocation type the layout applies: CALL, JUMP24, PC24, V4BX, MOVW_ABS_NC, MOVT_ABS, ABS32, REL32, TARGET1 and PREL31. Each site has a non-zero implicit addend where its type has one. It also holds an R_ARM_NONE site and an R_ARM_THM_CALL site, which the layout does not apply.

The two modules are relocatable (`ld -r`), like modules built by Kbuild. The flags are those of an ARMv5TE Linux 4.4 kernel with `CONFIG_FRAME_POINTER`.

```sh
ARMV5_GCC55_PREFIX=/path/to/arm-buildroot-linux-uclibcgnueabi- sh build.sh
```

The recipe reproduces all three objects byte for byte. The dumps come from the GNU `readelf` and `objdump` of the same Binutils: LLVM 23's ARMv5TE decoder prints `smull` (`e0c10392`) as `<unknown>`.
