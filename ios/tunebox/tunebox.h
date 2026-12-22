// What the Rust side (libtunebox.a) offers the Swift side. See src/ios.rs.
#pragma once
#include <stdint.h>

void tunebox_main(void);
void tunebox_free(char *p);
void tunebox_command(int32_t cmd, int64_t arg);
void tunebox_insets(int32_t top, int32_t bottom, int32_t keyboard);
void tunebox_picked_file(const char *name, const char *text);
char *tunebox_take_requests(void);
char *tunebox_now_playing(void);
void tunebox_text(const char *text);
void tunebox_key(int32_t k);
void tunebox_save(void);
