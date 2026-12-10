// x86Sim (GitHub issue #231, a Unity game launched while another app installs): a memory entry of a 16K guest page
// that holds 4K pages of several host mappings must leave the other mappings alone. Guest pages are 16K and the
// host's 4K, and dyld_sim maps images at 4K-aligned addresses next to the process's own memory. darlingserver's
// mach_make_memory_entry copied the whole 16K unit into a memfd and mapped it over the range with the protection of
// its first page: the next image's header became a copy (r--, no longer executable), and an image dyld_sim was mapping
// at that moment lost its header (dlopen's loader scan then faulted in dyld_sim).
// The 16K unit U (16K-aligned) is built from four 4K pages:
//   +0x0000  private anonymous, read-write ('A')          the memory the entry is made for
//   +0x1000  private file mapping, read+execute ('B')     an image's header, as dyld_sim maps it
//   +0x2000  shared file mapping, read-write ('C')
//   +0x3000  private anonymous, read-write ('D')
// mach_make_memory_entry_64(U, 16K) is made (as a 16K-page caller asks), then:
//   - the entry, mapped elsewhere, holds A B C D
//   - the anonymous pages are shared with the entry: a store to U+0 / U+0x3000 shows in the entry's mapping
//   - the file pages are still the files': a store to U+0x2000 reaches the file (pread), U+0x1000 is still r-x
// Prints "memshare: ok" and exits 0; a failed check prints what differs and exits 1.
// Built on Linux like the other probes (build/mac-build-arm64-tests.sh); run: tests/arm64/run.sh memshare.sim
#include <fcntl.h>
#include <mach/mach.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#define PG 0x1000
#define UNIT 0x4000

static int g_fail;
static void check(int ok, const char *what) {
    if (!ok) {
        printf("memshare: FAIL: %s\n", what);
        g_fail = 1;
    }
}

static int temp_file(const char *tag, char fill) {
    const char *dir = getenv("TMPDIR");
    char path[512];
    snprintf(path, sizeof path, "%s/memshare-%s-%d", dir && *dir ? dir : "/tmp", tag, (int)getpid());
    int fd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0600);
    if (fd < 0) {
        perror("open");
        exit(2);
    }
    unlink(path);
    char buf[PG];
    memset(buf, fill, sizeof buf);
    if (write(fd, buf, sizeof buf) != (ssize_t)sizeof buf) {
        perror("write");
        exit(2);
    }
    return fd;
}

static int all(const volatile char *p, char c) {
    for (int i = 0; i < PG; i++)
        if (p[i] != c) return 0;
    return 1;
}

static vm_prot_t prot_at(vm_address_t a) {
    vm_address_t addr = a;
    vm_size_t size = 0;
    vm_region_basic_info_data_64_t info;
    mach_msg_type_number_t count = VM_REGION_BASIC_INFO_COUNT_64;
    mach_port_t obj = MACH_PORT_NULL;
    if (vm_region_64(mach_task_self(), &addr, &size, VM_REGION_BASIC_INFO_64, (vm_region_info_t)&info, &count, &obj) != KERN_SUCCESS || addr > a)
        return -1;
    return info.protection;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    int f1 = temp_file("rx", 'B'), f2 = temp_file("rw", 'C');

    // a 16K-aligned unit, then each 4K page mapped over it
    char *raw = mmap(NULL, 2 * UNIT, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
    if (raw == MAP_FAILED) {
        perror("mmap");
        return 2;
    }
    char *u = (char *)(((unsigned long)raw + UNIT - 1) & ~(unsigned long)(UNIT - 1));
    if (mmap(u + PG, PG, PROT_READ | PROT_EXEC, MAP_PRIVATE | MAP_FIXED, f1, 0) != u + PG ||
        mmap(u + 2 * PG, PG, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_FIXED, f2, 0) != u + 2 * PG) {
        perror("mmap fixed");
        return 2;
    }
    memset(u, 'A', PG);
    memset(u + 3 * PG, 'D', PG);

    memory_object_size_t size = UNIT;
    mach_port_t entry = MACH_PORT_NULL;
    kern_return_t kr = mach_make_memory_entry_64(mach_task_self(), &size, (memory_object_offset_t)(unsigned long)u,
                                                 VM_PROT_READ | VM_PROT_WRITE, &entry, MACH_PORT_NULL);
    if (kr != KERN_SUCCESS) {
        printf("memshare: FAIL: mach_make_memory_entry_64: %d\n", kr);
        return 1;
    }
    vm_address_t e = 0;
    kr = vm_map(mach_task_self(), &e, UNIT, 0, VM_FLAGS_ANYWHERE, entry, 0, FALSE, VM_PROT_READ | VM_PROT_WRITE,
                     VM_PROT_READ | VM_PROT_WRITE, VM_INHERIT_NONE);
    if (kr != KERN_SUCCESS) {
        printf("memshare: FAIL: vm_map of the entry: %d\n", kr);
        return 1;
    }
    const volatile char *ev = (const volatile char *)(unsigned long)e;

    // the entry holds the unit's bytes
    check(all(ev, 'A') && all(ev + PG, 'B') && all(ev + 2 * PG, 'C') && all(ev + 3 * PG, 'D'), "the entry holds A B C D");
    // the neighbours are still what they were
    check(all(u + PG, 'B') && all(u + 2 * PG, 'C'), "the file pages still read B C");
    vm_prot_t p1 = prot_at((vm_address_t)(u + PG));
    if (p1 != (VM_PROT_READ | VM_PROT_EXECUTE)) {
        printf("memshare: FAIL: the private file page's protection is %#x, not r-x\n", p1);
        g_fail = 1;
    }
    // a store through the shared file mapping reaches the file
    memset(u + 2 * PG, 'c', PG);
    char buf[PG];
    check(pread(f2, buf, PG, 0) == PG && buf[0] == 'c' && buf[PG - 1] == 'c', "a store to the shared file page reaches the file");
    // the process's own pages are shared with the entry
    memset(u, 'a', PG);
    memset(u + 3 * PG, 'd', PG);
    check(all(ev, 'a'), "a store to U+0 shows in the entry");
    check(all(ev + 3 * PG, 'd'), "a store to U+0x3000 shows in the entry");
    // and the process still reads its own pages
    check(all(u, 'a') && all(u + 3 * PG, 'd'), "U's anonymous pages read back");

    vm_deallocate(mach_task_self(), e, UNIT);
    mach_port_deallocate(mach_task_self(), entry);
    if (g_fail) return 1;
    printf("memshare: ok\n");
    return 0;
}
