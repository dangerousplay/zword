/*
 * A minimal stand-in for the Linux kernel headers a small ARM32 platform
 * driver uses. The layouts are simplified, but the module mechanics follow
 * the kernel's: .modinfo strings, __ksymtab entries, init_module and
 * cleanup_module aliases, a .gnu.linkonce.this_module record, and the
 * ARMv5 interrupt mask idiom.
 */
#ifndef MOCK_KERNEL_H
#define MOCK_KERNEL_H

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef signed char s8;
typedef short s16;
typedef int s32;
typedef long long s64;
typedef unsigned int size_t;
typedef unsigned int gfp_t;
typedef int irqreturn_t;
typedef unsigned int resource_size_t;

#define NULL ((void *)0)
#define GFP_KERNEL 0xd0u
#define IRQ_NONE 0
#define IRQ_HANDLED 1
#define EINVAL 22
#define ENOMEM 12
#define ENOTTY 25
#define IORESOURCE_MEM 0x200

#define offsetof(type, member) __builtin_offsetof(type, member)
#define container_of(ptr, type, member) \
    ((type *)((char *)(ptr) - offsetof(type, member)))

struct device_node;

struct device {
    struct device *parent;
    const char *init_name;
    struct device_node *of_node;
    void *driver_data;
};

struct resource {
    resource_size_t start;
    resource_size_t end;
    const char *name;
    unsigned long flags;
};

struct platform_device {
    const char *name;
    int id;
    struct device dev;
    u32 num_resources;
    struct resource *resource;
};

struct of_device_id {
    char name[32];
    char type[32];
    char compatible[128];
    const void *data;
};

struct device_driver {
    const char *name;
    void *owner;
    const struct of_device_id *of_match_table;
};

struct platform_driver {
    int (*probe)(struct platform_device *);
    int (*remove)(struct platform_device *);
    void (*shutdown)(struct platform_device *);
    struct device_driver driver;
};

struct file;
struct inode;

struct file_operations {
    void *owner;
    long (*unlocked_ioctl)(struct file *, unsigned int, unsigned long);
    int (*open)(struct inode *, struct file *);
    int (*release)(struct inode *, struct file *);
};

struct list_head {
    struct list_head *next;
    struct list_head *prev;
};

struct module {
    int state;
    struct list_head list;
    char name[56];
    int (*init)(void);
    void (*exit)(void);
};

struct arm_delay_ops {
    void (*delay)(unsigned long);
    void (*const_udelay)(unsigned long);
    void (*udelay)(unsigned long);
    unsigned long ticks_per_jiffy;
};

extern struct arm_delay_ops arm_delay_ops;
#define udelay(n) arm_delay_ops.udelay(n)

extern int printk(const char *fmt, ...);
extern void *__kmalloc(size_t size, gfp_t flags);
extern void kfree(const void *ptr);
extern void *devm_kmalloc(struct device *dev, size_t size, gfp_t flags);
extern struct resource *platform_get_resource(struct platform_device *dev,
                                              unsigned int type, unsigned int num);
extern void *devm_ioremap_resource(struct device *dev, struct resource *res);
extern int platform_get_irq(struct platform_device *dev, unsigned int num);
extern int request_threaded_irq(unsigned int irq, irqreturn_t (*handler)(int, void *),
                                irqreturn_t (*thread_fn)(int, void *),
                                unsigned long flags, const char *name, void *dev);
extern void free_irq(unsigned int irq, void *dev_id);
extern int __platform_driver_register(struct platform_driver *drv, struct module *owner);
extern void platform_driver_unregister(struct platform_driver *drv);
extern unsigned long __copy_from_user(void *to, const void *from, unsigned long n);
extern unsigned long __copy_to_user(void *to, const void *from, unsigned long n);
extern struct module __this_module;
#define THIS_MODULE (&__this_module)

static inline void *devm_kzalloc(struct device *dev, size_t size, gfp_t gfp)
{
    return devm_kmalloc(dev, size, gfp | 0x8000u);
}

static inline void platform_set_drvdata(struct platform_device *pdev, void *data)
{
    pdev->dev.driver_data = data;
}

static inline void *platform_get_drvdata(struct platform_device *pdev)
{
    return pdev->dev.driver_data;
}

/* ARMv5 has no cpsid: the kernel masks IRQs through the CPSR. */
static inline unsigned long arch_local_irq_save(void)
{
    unsigned long flags, temp;
    __asm__ __volatile__("mrs %0, cpsr\n\torr %1, %0, #128\n\tmsr cpsr_c, %1"
                         : "=r"(flags), "=r"(temp) : : "memory", "cc");
    return flags;
}

static inline void arch_local_irq_restore(unsigned long flags)
{
    __asm__ __volatile__("msr cpsr_c, %0" : : "r"(flags) : "memory", "cc");
}

#define local_irq_save(flags) ((flags) = arch_local_irq_save())
#define local_irq_restore(flags) arch_local_irq_restore(flags)

static inline u32 readl(const volatile void *addr)
{
    u32 value = *(const volatile u32 *)addr;
    __asm__ __volatile__("" : : : "memory");
    return value;
}

static inline void writel(u32 value, volatile void *addr)
{
    __asm__ __volatile__("" : : : "memory");
    *(volatile u32 *)addr = value;
}

#define __stringify_1(x) #x
#define __stringify(x) __stringify_1(x)
#define __used __attribute__((__used__))

#define MODULE_INFO(tag, info)                                              \
    static const char __mod_##tag##__LINE__[]                               \
        __used __attribute__((section(".modinfo"), aligned(1))) = #tag "=" info
#define MODULE_LICENSE(text) MODULE_INFO(license, text)
#define MODULE_AUTHOR(text) MODULE_INFO(author, text)
#define MODULE_DESCRIPTION(text) MODULE_INFO(description, text)
#define MODULE_ALIAS(text) MODULE_INFO(alias, text)
#define MODULE_DEVICE_TABLE(type, name)                                     \
    extern const typeof(name) __mod_##type##__##name##_device_table         \
        __attribute__((unused, alias(__stringify(name))))

struct kernel_symbol {
    unsigned long value;
    const char *name;
};

#define __EXPORT_SYMBOL(sym, sec)                                           \
    extern typeof(sym) sym;                                                 \
    static const char __kstrtab_##sym[]                                     \
        __attribute__((section("__ksymtab_strings"), aligned(1))) = #sym;   \
    static const struct kernel_symbol __ksymtab_##sym                       \
        __used __attribute__((section("___ksymtab" sec "+" #sym), unused))  \
        = { (unsigned long)&sym, __kstrtab_##sym }
#define EXPORT_SYMBOL(sym) __EXPORT_SYMBOL(sym, "")
#define EXPORT_SYMBOL_GPL(sym) __EXPORT_SYMBOL(sym, "_gpl")

#define __init __attribute__((section(".init.text")))
#define __exit __attribute__((section(".exit.text")))

#define module_init(fn)                                                     \
    static inline int (*__inittest(void))(void) { return fn; }              \
    int init_module(void) __attribute__((alias(#fn)))
#define module_exit(fn)                                                     \
    static inline void (*__exittest(void))(void) { return fn; }             \
    void cleanup_module(void) __attribute__((alias(#fn)))

#endif
