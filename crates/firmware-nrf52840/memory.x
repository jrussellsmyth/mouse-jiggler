MEMORY
{
  FLASH  (rx) : ORIGIN = 0x26000,    LENGTH = 0xEA000 - 0x26000
  CONFIG (r)  : ORIGIN = 0xF3000,    LENGTH = 0x1000
  /* First 8 bytes of RAM (0x20000000..0x20000008) are reserved by Nordic's MBR
     for interrupt forwarding when booting under SoftDevice/Adafruit bootloader. */
  RAM    (rwx): ORIGIN = 0x20000008, LENGTH = 0x40000 - 8
}
