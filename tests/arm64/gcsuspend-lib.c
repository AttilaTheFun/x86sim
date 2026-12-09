// x86Sim (GitHub issue #231): the library gcsuspend.sim dlopens and dlcloses in a loop (gcsuspend.c).
unsigned long gcsuspend_lib_mix(unsigned long x) { return (x ^ 0x231231231ul) * 3; }
