#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

bool boarnote_render_graphic(
    const char * _Nonnull source, const char * _Nonnull kind, bool dark, uint32_t size,
    void (* _Nonnull sink)(void * _Nonnull, const uint8_t * _Nonnull, size_t, uint32_t, uint32_t),
    void * _Nonnull context
);

bool boarnote_derive_note_key(
    const uint8_t * _Nonnull password, size_t password_length,
    const uint8_t * _Nonnull salt, size_t salt_length, uint8_t * _Nonnull key
);

// A null result means success. Release a non-null message with boarnote_backup_free_error.
char * _Nullable boarnote_backup_write(const char * _Nonnull archive, const char * _Nonnull library, const char * _Nonnull root);
char * _Nullable boarnote_backup_unpack(const char * _Nonnull archive, const char * _Nonnull stage);
char * _Nullable boarnote_backup_install(const char * _Nonnull stage, const char * _Nonnull root);
void boarnote_backup_free_error(char * _Nonnull message);

char * _Nullable boarnote_cloud_request(
    const char * _Nonnull request, const uint8_t * _Nullable bytes, size_t length,
    void (* _Nonnull sink)(void * _Nonnull, const uint8_t * _Nonnull, size_t),
    void * _Nonnull context
);

#import "../../apple/CloudWorkspace.h"
