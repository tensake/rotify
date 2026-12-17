SECTIONS {
  .rotify_tls_roots ALIGN(0x4000) : { KEEP(*(.rodata.*ROTIFY_TRUST_DER*)) }
  .rotify_tls_roots_pad : { . = ALIGN(0x4000); }
}
INSERT AFTER .eh_frame;
ASSERT(SIZEOF(.rotify_tls_roots) == 49875, "TLS DER cold pack missing or size mismatch");
