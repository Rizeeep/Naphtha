# V3.0 settings: one file, one schema, three views

Status: V3.0 (topic T5). Engine, launcher and Bogdy Menu all follow this contract.

## Files (all in the title's data folder, `data\7952987A\`, `BOGDY_DATA_DIR`)

| File | Writer | Readers | What |
|---|---|---|---|
| `settings.ini` | launcher (game closed), engine (game open: F10, Bogdy Menu exports, requests) | everyone | the only place a setting's value lives |
| `settings.schema.json` | engine (every start; `bogdy settings-schema <path>`); copy shipped in the package at `scripts\settings.schema.json` | launcher, Bogdy Menu | which settings exist (generated from `SETTINGS`) |
| `effective.json` | engine (start and after every change) | launcher, Bogdy Menu | the value in use, where it comes from, lock |
| `settings.request` | launcher (game open) | engine (consumes and deletes it) | `key = value` lines to apply now |

Windows: `%LOCALAPPDATA%\VIctoryBogdy\data\7952987A\`. Linux: the same folder below the
launcher's private folder (`storage::title_dir`), whatever `BOGDY_DATA_DIR` points to. Only plain
files are used (no named pipes), so the channel is identical on Windows, Wine/Proton and Linux.

## settings.ini

`key = value` lines, `[section]` headers per page, `;` or `#` comments (also after a value: the value ends at the first `;` or `#`). `default` means "the engine's /
the title's own value". Unknown keys are kept. Values are the choice texts of the schema (English,
lowercase as listed). Save protocol (engine and launcher alike):

1. read the file text (`previous`), parse, set the changed keys (keep every other line);
2. write a sibling `settings.ini.<pid>.<n>.new` with `create_new`, flush/fsync;
3. read the file again; if it is not byte-identical to `previous`, delete the temp and retry
   (someone else wrote it);
4. rename the temp over `settings.ini`.

## settings.schema.json (schema 1)

```json
{
  "schema": 1,
  "engine": "3.1.1",
  "file": "settings.ini",
  "groups": [ { "id": "display", "label": { "en": "Display", "es": "Pantalla" } } ],
  "settings": [
    {
      "key": "frame_generation",
      "group": "upscaling",
      "section": "picture",
      "label": { "en": "Frame generation", "es": "Generación de fotogramas" },
      "about": { "en": "...", "es": "..." },
      "type": "choice",
      "values": ["off", "2x", "3x", "4x", "6x"],
      "value_labels": { "en": { "off": "off" }, "es": { "off": "no" } },
      "offers": { "amd": ["off", "2x"] },
      "default": "default",
      "layer_default": "off",
      "apply": "live",
      "restart_reason": null,
      "prepare": false,
      "requires": { "vendor": "amd", "rt": false },
      "force_env": "VICTORY_FORCE_FRAME_GENERATION",
      "alias_env": "BOGDY_FRAME_GENERATION",
      "views": ["launcher", "f10", "bm"],
      "level": "basic",
      "read_only": false,
      "implies": { }
    }
  ]
}
```

* `type`: `choice` (one of `values`, or `default`) or `info` (read only, `values` empty).
* `offers.amd`: the values offered on a Radeon (the engine's `Setting::offers`); the file keeps any
  value of `values`. Views must offer `default` + `offers.amd`.
* `apply`: `live` (at once), `reset` (at once, by the title's frame reset), `restart` (next start;
  `restart_reason` says why). `prepare`: true when a change also needs a new PREPARE (restart +
  prepare; the launcher prepares again before the next start).
* `requires.vendor`: `"amd"` or `null`; `requires.rt`: needs hardware ray tracing (RDNA 2+).
* `views`: where the row is shown. `level`: `basic`, `advanced`, `expert` (behind an "advanced"
  toggle) or `hidden` (file only, `views` empty).
* `implies`: for preset rows (`picture_mode`, `texture_preset`): value -> `{ key: value }` written
  together with it, exactly as F10 writes them.
* Every setting has `label.en`, `label.es`, `about.en`, `about.es` (a test fails otherwise).

## effective.json

```json
{
  "schema": 1, "pid": 1234, "written_ms": 1766150000000,
  "settings": {
    "hdr": { "file": "default", "value": "auto", "origin": "default",
             "lock": null, "pending": false, "apply": "restart" }
  },
  "last_request": { "ok": ["hdr=on"], "refused": ["foo=bar: unknown setting"] }
}
```

`origin`: `file` (settings.ini), `default`, `suggested` (an old launcher/script variable used
while the file says `default`), `forced` (a `VICTORY_FORCE_<KEY>` variable, this session only),
`preset` (a preset row put it in). `lock` is a sentence when forced or read only. `pending`: the
file value waits for a restart.

## Priority (one rule)

`VICTORY_FORCE_<KEY>` (tests / safe mode, shown as LOCKED "this session" in every view) >
`settings.ini` > old variables as suggestions (only while the file says `default`) > defaults.
Gone: `VICTORY_F10_START`, `BOGDY_FRAME_GENERATOR_START`, `BOGDY_*_DEFAULT`, the RT and picture
mode locks. `BOGDY_SETTINGS_SINGLE_SOURCE=0` restores the V2.8 rule (variables fix rows) for a
comparison run.

## Engine exports (bogdy.exe / victory-amd.exe, looked up with GetProcAddress)

```c
uint32_t bogdy_setting_schema(char *buf, uint32_t cap);                 /* schema JSON */
uint32_t bogdy_setting_list(char *buf, uint32_t cap);                   /* effective JSON */
uint32_t bogdy_setting_get(const char *key, char *buf, uint32_t cap);   /* file value text */
int32_t  bogdy_setting_set(const char *key, const char *value);
```

The three text calls return the length in bytes including the NUL; they write at most `cap`
bytes (NUL-terminated when `cap > 0`). Call with `buf = NULL, cap = 0` to size. `get` returns 0
for an unknown key. `set` returns 0 applied now, 1 applied by a frame reset, 2 saved for the next
start; negative: -1 unknown key, -2 value not taken, -3 forced this session, -4 read only,
-5 settings not loaded yet, -6 settings.ini could not be saved. Thread safe; may block a few ms.

## Launcher

* Game closed: edits `settings.ini` with the save protocol above. Game open: writes
  `settings.request` atomically (merge with an existing one, temp + rename); the engine applies
  each line through the same path as F10 and deletes the file. Then reads `effective.json`.
* The Play page builds its rows from the schema (version package copy first, else the data folder
  copy) and shows `origin`/`lock`/`pending` from `effective.json`.
* For an engine with a schema it sends none of: `VICTORY_F10_START`, `BOGDY_PRESET_PS5`,
  `RT=`, `FRAME_GENERATION=2x`, `BOGDY_UPSCALER_SCALE`, `VICTORY_PICTURE_MODE` locks. Older engines
  keep their old path untouched.

## Keys

F10: the engine menu. F2: Bogdy Menu. (No F1 menu exists any more.)
