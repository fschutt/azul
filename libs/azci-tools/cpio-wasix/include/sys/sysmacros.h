/* wasix-libc has no major(), minor() or makedev(): the Linux x86-64 encoding of dev_t (as glibc's sys/sysmacros.h), so cpio writes the device
   numbers of an archive as Linux would. Found as <sys/sysmacros.h> through -I. */
#ifndef AZCI_SYSMACROS_SHIM_H
#define AZCI_SYSMACROS_SHIM_H
#include <sys/types.h>
#ifndef major
#define major(dev) ((unsigned int) ((((unsigned long long) (dev) >> 8) & 0xfffu) | (((unsigned long long) (dev) >> 32) & ~0xfffu)))
#define minor(dev) ((unsigned int) (((unsigned long long) (dev) & 0xffu) | (((unsigned long long) (dev) >> 12) & ~0xffu)))
#define makedev(maj, min) ((dev_t) ((((unsigned long long) (maj) & 0xfffu) << 8) | (((unsigned long long) (maj) & ~0xfffu) << 32) | ((unsigned long long) (min) & 0xffu) | (((unsigned long long) (min) & ~0xffu) << 12)))
#endif
#endif
