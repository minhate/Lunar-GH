#pragma once
// Lunar-GH + GHMODS: Canonical Binary & Runtime Structs for God Hand (SLUS-21503)
// Verified empirically from SLUS_215.03 and etc/core.bin.

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// -----------------------------------------------------------------------------
// 1. Clover Studio Generic Container Header (.DAT, .BIN, .SCP, .CMP, .EFF, .AKT)
// -----------------------------------------------------------------------------
// Layout:
//   uint32_t file_count;
//   uint32_t offsets[file_count];   // 0 = empty slot; else >= 4 + 8*file_count (aligned 16 or 32)
//   char     exts[file_count][4];   // ASCII 4CC (e.g. "SEQ\0", "MOT\0", "TM3\0", "SCP\0")
//   uint8_t  pad[];                 // zero-padded to align(16 or 32)

// -----------------------------------------------------------------------------
// 2. Skill / Technique Shop Table ("SLD\0" in etc/core.bin[4] and [5])
// -----------------------------------------------------------------------------
typedef struct GhSldHeader {
    char     magic[4];      // "SLD\0" (0x00444C53)
    uint32_t version;       // 2
    uint32_t count;         // 114 obtainable techniques (0x72)
    uint32_t base_vals[3];  // 2000, 1500, 5000
} GhSldHeader;              // 24 bytes

typedef struct GhSkillShopEntry {
    uint32_t flags;         // category / stage unlock / shop flags
    uint16_t skill_id_lo;   // low 16-bit index
    uint16_t slot_group;    // group / tier index
    uint32_t sort_key;      // display/sort parameter
    uint16_t skill_id;      // 0..113 (matches cCoreSaveData.skill[id])
    int16_t  prereq_id;     // -1 (0xFFFF) if none
    uint32_t unk10;
    uint32_t unk14;
    uint32_t price[3];      // Gold price for Lv1, Lv2, Lv3 (e.g. 6000..600000)
} GhSkillShopEntry;         // 36 bytes (total SLD = 24 + 114*36 = 4128 bytes)

// -----------------------------------------------------------------------------
// 3. Roulette / God Reel Table (SLUS_215.03 @ 0x0042AD58, 31 entries: 0..30)
// -----------------------------------------------------------------------------
typedef struct GhRouletteEntry {
    uint32_t id;            // 0..30 (note: id=11 is 0-orb Dead Pan, shop_flag=0xFF)
    uint32_t name_msg_id;   // core_usa.bin bank 3 ID (0x30D1..0x30EF)
    uint32_t desc_msg_id;   // core_usa.bin bank 2 ID (0x2085..0x20A3)
    uint32_t price;         // Gold price in shop
    uint32_t cost_and_shop; // bits 8..15: orb cost (0..3), bits 0..7: shop unlock (0xFF = not sold)
} GhRouletteEntry;          // 20 bytes

// -----------------------------------------------------------------------------
// 4. Shop Upgrade Table (SLUS_215.03 @ 0x0042AB60)
// -----------------------------------------------------------------------------
typedef struct GhShopUpgradeEntry {
    uint32_t id;
    int32_t  prereq_id;
    uint32_t name_msg_id;
    uint32_t desc_msg_id;
    uint32_t price;
    uint32_t flags;
    uint32_t tier;
} GhShopUpgradeEntry;       // 28 bytes

// -----------------------------------------------------------------------------
// 5. Runtime Save & GameWork Addresses (SLUS-21503)
// -----------------------------------------------------------------------------
#define GH_ADDR_CORE_SAVE_PTR   0x00569B70u // points to cCoreSaveData (0x005686D0, size 0x14A0)
#define GH_ADDR_GAME_WORK       0x007474A0u // GameWork block
#define GH_ADDR_ROULETTE_TABLE  0x0042AD58u // 31 x GhRouletteEntry (20B)
#define GH_ADDR_SYMTAB_START    0x004133D4u // 1353 entries x 12B (hash, name*, addr)
#define GH_ADDR_SYMTAB_END      0x00417334u

typedef struct GhCoreSaveCombo {
    int32_t id[6];          // equipped skill IDs (-1 = empty)
    int8_t  lv[6];
    uint8_t pad[2];
    int32_t max_slots;      // 4..6 for Square chain, 1 for single buttons
} GhCoreSaveCombo;          // 0x24 bytes

// Key offsets inside cCoreSaveData (base 0x005686D0):
//   +0x01C (0x005686EC): difficulty level (0x0000..0x1400)
//   +0x020 (0x005686F0): gold (u32)
//   +0x0A8 (0x00568778): roulette orbs
//   +0x0B0 (0x00568780): int8_t skill[0x80] (-1 = not owned)
//   +0x130 (0x00568800): uint32_t god_reel_mask (31 bits used)
//   +0x1B0 (0x00568880): GhCoreSaveCombo combo[6]
//   +0xBC4              : end of vanilla-touched fields (0x8DC trailing bytes unused until 0x14A0)

#ifdef __cplusplus
}
#endif
