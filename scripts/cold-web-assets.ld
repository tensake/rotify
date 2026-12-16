/* Add one cold read-only output section; preserve LLD's default ELF layout. */
SECTIONS {
  .rotify_web_assets ALIGN(0x4000) : {
    KEEP(*(.rotify.web.assets))
  }
}
INSERT AFTER .rodata;
