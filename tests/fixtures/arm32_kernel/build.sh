#!/bin/sh
# Rebuild the ARM32 kernel-module fixtures and their reference dumps. See
# README.md for the pinned toolchains.
#
# demo_platform-gcc55.ko    GCC 5.5 + Binutils 2.29.1, the ARMv5 flags of a
#                           Linux 4.4 kernel with CONFIG_FRAME_POINTER: APCS
#                           frames (mov ip, sp; push {..., fp, ip, lr, pc}).
# demo_platform-clang.ko    Clang/LLD, the same source with AAPCS frames.
set -eu
cd "$(dirname "$0")"
gcc55=${ARMV5_GCC55_PREFIX:-arm-buildroot-linux-uclibcgnueabi-}
clang=${CLANG:-clang}

common="-O2 -std=gnu89 -nostdinc -ffreestanding -Iinclude -fno-common -fno-strict-aliasing \
 -fno-delete-null-pointer-checks -fno-stack-protector -fno-pic"
gcc_arm="-mabi=aapcs-linux -mno-thumb-interwork -marm -march=armv5te -mtune=arm9tdmi \
 -msoft-float -fno-omit-frame-pointer -mapcs -mno-sched-prolog -fno-dwarf2-cfi-asm"
clang_arm="--target=armv5te-unknown-linux-gnueabi -marm -mfloat-abi=soft"

for unit in demo_platform demo_platform.mod; do
    "${gcc55}gcc" $common $gcc_arm -c -o "$unit-gcc55.o" "$unit.c"
    "$clang" $common $clang_arm -c -o "$unit-clang.o" "$unit.c"
done
"${gcc55}ld" -r -o demo_platform-gcc55.ko demo_platform-gcc55.o demo_platform.mod-gcc55.o
ld.lld -r -o demo_platform-clang.ko demo_platform-clang.o demo_platform.mod-clang.o
rm -f demo_platform-gcc55.o demo_platform.mod-gcc55.o demo_platform-clang.o demo_platform.mod-clang.o
# One site per relocation type; MOVW/MOVT need ARMv7, the layout does not.
"${gcc55}gcc" -march=armv7-a -marm -c -o relocs-gcc55.o relocs.S

for f in demo_platform-gcc55.ko demo_platform-clang.ko relocs-gcc55.o; do
    # GNU tools: LLVM 23's armv5te decoder prints SMULL (e0c10392) as <unknown>.
    "${gcc55}readelf" -W -h -S -s -r "$f" > "$f.readelf.txt"
    "${gcc55}objdump" -d -r "$f" > "$f.objdump.txt"
done
