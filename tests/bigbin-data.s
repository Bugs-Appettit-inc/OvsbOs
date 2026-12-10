/* bigbin-data.s — .rodata de ~100 MB p/ o teste do loader.
 *
 * `.fill` emite os bytes em streaming (o `as` nao segura o array
 * inteiro na memoria, ao contrario do cc1 com um initializer C de
 * 100 MB — que morre de OOM no host). O valor 0x5A em todas as
 * posicoes e o que o bigbin.c confere por amostragem.
 */
	.section .rodata
	.globl big
	.type big, @object
big:
	.fill 104857600, 1, 0x5A
	.size big, 104857600

	.section .note.GNU-stack,"",@progbits
