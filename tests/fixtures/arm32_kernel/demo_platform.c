/*
 * A small ARM32 platform driver for decompiler fixtures. It exercises the
 * shapes vendor kernel modules are made of: a private state structure
 * reached through drvdata and container_of, MMIO through readl and writel,
 * the CPSR interrupt mask, an ioctl switch dense enough for a jump table,
 * byte, halfword and doubleword fields, 32x32->64 multiplies, 64-bit
 * division through the EABI helpers, and an exported symbol.
 */
#include "mock_kernel.h"

#define DEMO_CTRL 0x00
#define DEMO_STATUS 0x04
#define DEMO_IRQ_MASK 0x08
#define DEMO_DATA 0x0c
#define DEMO_ENABLE 0x1u
#define DEMO_IRQ_PENDING 0x100u

struct demo_stats {
    u64 bytes;
    u32 frames;
    u16 errors;
    u8 last_code;
    s8 bias;
};

struct demo_priv {
    struct platform_device *pdev;
    void *regs;
    int irq;
    u32 clock_hz;
    struct demo_stats stats;
    s16 offset;
    u16 divider;
    u8 mode;
    u8 channel;
    struct list_head node;
};

struct demo_ioctl_arg {
    u32 value;
    u32 extra;
};

static struct demo_priv *demo_global;

static void demo_set_bits(struct demo_priv *priv, u32 reg, u32 bits, int on)
{
    unsigned long flags;
    u32 value;

    local_irq_save(flags);
    value = readl((char *)priv->regs + reg);
    if (on)
        value |= bits;
    else
        value &= ~bits;
    writel(value, (char *)priv->regs + reg);
    local_irq_restore(flags);
}

static struct demo_priv *demo_from_node(struct list_head *node)
{
    return container_of(node, struct demo_priv, node);
}

u32 demo_rate_to_divider(u32 clock_hz, u32 rate)
{
    u64 scaled;

    if (!rate)
        return 0;
    scaled = (u64)clock_hz * 16u;
    return (u32)(scaled / rate);
}
EXPORT_SYMBOL_GPL(demo_rate_to_divider);

static u32 demo_mix(u32 a, u32 b, int shift)
{
    u32 rotated = (a >> (shift & 31)) | (a << ((32 - shift) & 31));
    return (rotated ^ ~b) + (a & 0xff00ff00u) - (b >> 3);
}

static s32 demo_scale(s32 sample, s8 bias, s16 offset)
{
    s64 wide = (s64)sample * (s64)(offset + bias);
    return (s32)(wide >> 8);
}

static irqreturn_t demo_irq(int irq, void *dev_id)
{
    struct demo_priv *priv = dev_id;
    u32 status = readl((char *)priv->regs + DEMO_STATUS);

    if (!(status & DEMO_IRQ_PENDING))
        return IRQ_NONE;
    priv->stats.frames++;
    priv->stats.bytes += status & 0xff;
    priv->stats.last_code = (u8)(status >> 16);
    if (status & 0x8000)
        priv->stats.errors++;
    writel(status, (char *)priv->regs + DEMO_STATUS);
    return IRQ_HANDLED;
}

static long demo_ioctl(struct file *file, unsigned int cmd, unsigned long arg)
{
    struct demo_priv *priv = demo_global;
    struct demo_ioctl_arg io;
    long ret = 0;

    if (!priv)
        return -EINVAL;
    if (__copy_from_user(&io, (const void *)arg, sizeof(io)))
        return -EINVAL;

    switch (cmd) {
    case 0:
        demo_set_bits(priv, DEMO_CTRL, DEMO_ENABLE, 1);
        break;
    case 1:
        demo_set_bits(priv, DEMO_CTRL, DEMO_ENABLE, 0);
        break;
    case 2:
        io.value = priv->stats.frames;
        io.extra = (u32)(priv->stats.bytes >> 32);
        break;
    case 3:
        priv->divider = (u16)demo_rate_to_divider(priv->clock_hz, io.value);
        writel(priv->divider, (char *)priv->regs + DEMO_DATA);
        break;
    case 4:
        priv->mode = (u8)io.value;
        priv->channel = (u8)io.extra;
        break;
    case 5:
        io.value = demo_mix(io.value, io.extra, priv->mode);
        break;
    case 6:
        io.value = (u32)demo_scale((s32)io.value, priv->stats.bias, priv->offset);
        break;
    case 7:
        priv->stats.bias = (s8)io.value;
        priv->offset = (s16)io.extra;
        break;
    default:
        return -ENOTTY;
    }
    if (__copy_to_user((void *)arg, &io, sizeof(io)))
        ret = -EINVAL;
    return ret;
}

static int demo_open(struct inode *inode, struct file *file)
{
    return demo_global ? 0 : -EINVAL;
}

static int demo_release(struct inode *inode, struct file *file)
{
    return 0;
}

static const struct file_operations demo_fops = {
    .owner = THIS_MODULE,
    .unlocked_ioctl = demo_ioctl,
    .open = demo_open,
    .release = demo_release,
};

const struct file_operations *demo_get_fops(void)
{
    return &demo_fops;
}
EXPORT_SYMBOL(demo_get_fops);

static int demo_probe(struct platform_device *pdev)
{
    struct demo_priv *priv;
    struct resource *res;
    int ret, i;

    priv = devm_kzalloc(&pdev->dev, sizeof(*priv), GFP_KERNEL);
    if (!priv)
        return -ENOMEM;
    res = platform_get_resource(pdev, IORESOURCE_MEM, 0);
    priv->regs = devm_ioremap_resource(&pdev->dev, res);
    if (!priv->regs)
        return -ENOMEM;
    priv->pdev = pdev;
    priv->clock_hz = 24000000;
    priv->node.next = &priv->node;
    priv->node.prev = &priv->node;
    priv->irq = platform_get_irq(pdev, 0);
    ret = request_threaded_irq(priv->irq, demo_irq, NULL, 0, "demo", priv);
    if (ret) {
        printk("demo: irq %d: %d\n", priv->irq, ret);
        return ret;
    }
    for (i = 0; i < 4; i++) {
        writel(0, (char *)priv->regs + DEMO_IRQ_MASK);
        udelay(10);
    }
    demo_set_bits(priv, DEMO_IRQ_MASK, DEMO_IRQ_PENDING, 1);
    platform_set_drvdata(pdev, priv);
    demo_global = demo_from_node(&priv->node);
    return 0;
}

static int demo_remove(struct platform_device *pdev)
{
    struct demo_priv *priv = platform_get_drvdata(pdev);

    demo_set_bits(priv, DEMO_CTRL, DEMO_ENABLE | DEMO_IRQ_PENDING, 0);
    free_irq(priv->irq, priv);
    demo_global = NULL;
    return 0;
}

static const struct of_device_id demo_of_match[] = {
    { .compatible = "example,demo" },
    { }
};
MODULE_DEVICE_TABLE(of, demo_of_match);

static struct platform_driver demo_driver = {
    .probe = demo_probe,
    .remove = demo_remove,
    .driver = {
        .name = "demo",
        .of_match_table = demo_of_match,
    },
};

static int __init demo_init(void)
{
    printk("demo: init\n");
    return __platform_driver_register(&demo_driver, THIS_MODULE);
}

static void __exit demo_exit(void)
{
    platform_driver_unregister(&demo_driver);
}

module_init(demo_init);
module_exit(demo_exit);

MODULE_LICENSE("GPL");
MODULE_AUTHOR("zword fixtures");
MODULE_DESCRIPTION("ARM32 platform driver fixture");
MODULE_ALIAS("of:N*T*Cexample,demo");
