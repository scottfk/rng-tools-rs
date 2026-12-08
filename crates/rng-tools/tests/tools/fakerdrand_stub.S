/*
 * fakerdrand_stub.S - stand-ins for single RDRAND and RDSEED instructions, for a
 * copy of rngd's rdrand_asm.S in which each is replaced by a call to one of these
 *
 * 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk
 *
 * Like the instruction, each puts 64 bits in its register and sets CF when it
 * succeeds; it keeps every other register. It calls fake_rdrand64() or
 * fake_rdseed64() (fakerdrand.c). The callers are leaf functions entered with
 * %rsp = 8 mod 16, so after the call and eight pushes, %rsp is 0 mod 16.
 */

.macro FAKE name, fn, reg, keep
	.text
	.globl \name
	.type \name, @function
\name:
	push	\keep
	push	%rcx
	push	%rsi
	push	%rdi
	push	%r8
	push	%r9
	push	%r10
	push	%r11
	sub	$16, %rsp
	mov	%rsp, %rdi
	call	\fn
	bt	$0, %eax		/* CF = success (before \reg, which may be %rax) */
	mov	(%rsp), \reg		/* (no flags) */
	lea	16(%rsp), %rsp		/* (no flags) */
	pop	%r11
	pop	%r10
	pop	%r9
	pop	%r8
	pop	%rdi
	pop	%rsi
	pop	%rcx
	pop	\keep
	ret
	.size \name, .-\name
.endm

FAKE fake_rdrand_rdx, fake_rdrand64, %rdx, %rax
FAKE fake_rdrand_rax, fake_rdrand64, %rax, %rdx
FAKE fake_rdseed_rax, fake_rdseed64, %rax, %rdx

	.section .note.GNU-stack,"",@progbits
