# Machine code that every Linux program starts with. It is written by hand because
# these few functions need the bare stack or must not call themselves.
#   as start.s -o start.o && objcopy -O binary -j .text start.o start.bin
# The linker knows the functions by their position: see NAMES in link.rs.
.intel_syntax noprefix
.text

# 0: the entry point. The linker writes the distance to `_start` into the call.
    xor ebp, ebp
    call .+5
    ud2

# 16: int vant_thread(flags, stack_top, id_address, code, data, local)
.balign 16
    sub rsi, 16
    mov [rsi], rcx
    mov [rsi + 8], r8
    mov r10, rdx
    mov r8, r9
    mov eax, 56                 # clone
    syscall
    test rax, rax
    jz 1f
    ret
1:  xor ebp, ebp
    pop rax
    pop rdi
    call rax
    xor edi, edi
    mov eax, 60                 # exit, this thread only
    syscall
    ud2

# 80: int vant_local(): the number at the start of this thread's own memory
.org 80
    mov rax, fs:[0]
    ret

# 96: void *memcpy(to, from, count), also memmove
.org 96
    mov rax, rdi
    cmp rdx, 16
    jb 3f
    cmp rdx, 32
    ja 1f
    movups xmm0, [rsi]
    movups xmm1, [rsi + rdx - 16]
    movups [rdi], xmm0
    movups [rdi + rdx - 16], xmm1
    ret
1:  mov rcx, rdi
    sub rcx, rsi
    cmp rcx, rdx
    jb 2f
    # forwards; the last 32 bytes are read first, in case the areas overlap
    movups xmm2, [rsi + rdx - 16]
    movups xmm3, [rsi + rdx - 32]
    lea r8, [rdi + rdx]
11: movups xmm0, [rsi]
    movups xmm1, [rsi + 16]
    movups [rdi], xmm0
    movups [rdi + 16], xmm1
    add rsi, 32
    add rdi, 32
    sub rdx, 32
    cmp rdx, 32
    ja 11b
    movups [r8 - 16], xmm2
    movups [r8 - 32], xmm3
    ret
    # backwards
2:  movups xmm2, [rsi]
    movups xmm3, [rsi + 16]
22: movups xmm0, [rsi + rdx - 16]
    movups xmm1, [rsi + rdx - 32]
    movups [rdi + rdx - 16], xmm0
    movups [rdi + rdx - 32], xmm1
    sub rdx, 32
    cmp rdx, 32
    ja 22b
    movups [rdi], xmm2
    movups [rdi + 16], xmm3
    ret
3:  cmp rdx, 8
    jb 4f
    mov r8, [rsi]
    mov r9, [rsi + rdx - 8]
    mov [rdi], r8
    mov [rdi + rdx - 8], r9
    ret
4:  cmp rdx, 4
    jb 5f
    mov r8d, [rsi]
    mov r9d, [rsi + rdx - 4]
    mov [rdi], r8d
    mov [rdi + rdx - 4], r9d
    ret
5:  test rdx, rdx
    jz 6f
    mov rcx, rdx
    shr rcx, 1
    movzx r8d, byte ptr [rsi]
    movzx r9d, byte ptr [rsi + rcx]
    movzx r10d, byte ptr [rsi + rdx - 1]
    mov [rdi], r8b
    mov [rdi + rcx], r9b
    mov [rdi + rdx - 1], r10b
6:  ret

# 384: void *memset(to, byte, count)
.org 384
    mov rax, rdi
    movzx esi, sil
    movabs rcx, 0x0101010101010101
    imul rsi, rcx
    cmp rdx, 16
    jb 3f
    movq xmm0, rsi
    punpcklqdq xmm0, xmm0
    lea r8, [rdi + rdx - 16]
1:  movups [rdi], xmm0
    add rdi, 16
    cmp rdi, r8
    jb 1b
    movups [r8], xmm0
    ret
3:  cmp rdx, 8
    jb 4f
    mov [rdi], rsi
    mov [rdi + rdx - 8], rsi
    ret
4:  cmp rdx, 4
    jb 5f
    mov [rdi], esi
    mov [rdi + rdx - 4], esi
    ret
5:  test rdx, rdx
    jz 6f
    mov [rdi], sil
    mov [rdi + rdx - 1], sil
    shr rdx, 1
    mov [rdi + rdx], sil
6:  ret

# 512: int memcmp(a, b, count), also bcmp
.org 512
    xor ecx, ecx
1:  lea r8, [rcx + 8]
    cmp r8, rdx
    ja 2f
    mov r9, [rdi + rcx]
    cmp r9, [rsi + rcx]
    jne 2f
    mov rcx, r8
    jmp 1b
2:  cmp rcx, rdx
    jae 3f
    movzx eax, byte ptr [rdi + rcx]
    movzx r8d, byte ptr [rsi + rcx]
    inc rcx
    sub eax, r8d
    jz 2b
    ret
3:  xor eax, eax
    ret

# 576: int vant_syscall(number, a, b, c, d, e, f), for the quick code generator
.org 576
    mov rax, rdi
    mov rdi, rsi
    mov rsi, rdx
    mov rdx, rcx
    mov r10, r8
    mov r8, r9
    mov r9, [rsp + 8]
    syscall
    ret
.balign 16
