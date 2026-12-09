#ifndef QSORIPPER_EXTRA_FIELDS_H
#define QSORIPPER_EXTRA_FIELDS_H

#include <stddef.h>
#include <stdint.h>

typedef struct {
    char *key;
    size_t key_len;
    char *value;
    size_t value_len;
} ExtraField;

typedef struct {
    ExtraField *items;
    size_t count;
    size_t capacity;
} ExtraMap;

int extra_map_append(ExtraMap *map, const char *key, size_t key_len, const char *value, size_t value_len);
int extra_map_replace(ExtraMap *map, size_t index, const char *key, size_t key_len, const char *value, size_t value_len);
int extra_map_clone(ExtraMap *destination, const ExtraMap *source);
int extra_map_equal(const ExtraMap *left, const ExtraMap *right);
void extra_map_remove(ExtraMap *map, size_t index);
void extra_map_free(ExtraMap *map);
int extra_frame_encode(const char *base, size_t base_len, int replace, const ExtraMap *map,
                       unsigned char **out, size_t *out_len);
int extra_frame_encode_resolution(const char *base, size_t base_len, int replace, const ExtraMap *map,
                                  const char *conflict, size_t conflict_len, const uint32_t *choices,
                                  size_t count, unsigned char **out, size_t *out_len);
int extra_frame_decode(const unsigned char *bytes, size_t length, char **base, size_t *base_len,
                       int *replace, ExtraMap *map);

#endif
