#include "extra_fields.h"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static char *copy_bytes(const char *data, size_t length)
{
    if (length == SIZE_MAX || (!data && length)) return NULL;
    char *copy = malloc(length + 1);
    if (!copy) return NULL;
    if (length) memcpy(copy, data, length);
    copy[length] = '\0';
    return copy;
}

int extra_map_append(ExtraMap *map, const char *key, size_t key_len, const char *value, size_t value_len)
{
    if (!map) return 0;
    char *key_copy = copy_bytes(key, key_len);
    char *value_copy = copy_bytes(value, value_len);
    if (!key_copy || !value_copy) { free(key_copy); free(value_copy); return 0; }
    if (map->count == map->capacity) {
        if (map->capacity > SIZE_MAX / 2 / sizeof(*map->items)) { free(key_copy); free(value_copy); return 0; }
        size_t capacity = map->capacity ? map->capacity * 2 : 4;
        ExtraField *items = realloc(map->items, capacity * sizeof(*items));
        if (!items) { free(key_copy); free(value_copy); return 0; }
        map->items = items;
        map->capacity = capacity;
    }
    map->items[map->count++] = (ExtraField){key_copy, key_len, value_copy, value_len};
    return 1;
}

int extra_map_replace(ExtraMap *map, size_t index, const char *key, size_t key_len, const char *value, size_t value_len)
{
    if (!map || index >= map->count) return 0;
    char *key_copy = copy_bytes(key, key_len);
    char *value_copy = copy_bytes(value, value_len);
    if (!key_copy || !value_copy) { free(key_copy); free(value_copy); return 0; }
    free(map->items[index].key);
    free(map->items[index].value);
    map->items[index] = (ExtraField){key_copy, key_len, value_copy, value_len};
    return 1;
}

int extra_map_clone(ExtraMap *destination, const ExtraMap *source)
{
    if (!destination || !source || destination == source) return 0;
    ExtraMap result = {0};
    for (size_t i = 0; i < source->count; ++i) {
        const ExtraField *item = &source->items[i];
        if (!extra_map_append(&result, item->key, item->key_len, item->value, item->value_len)) {
            extra_map_free(&result);
            return 0;
        }
    }
    extra_map_free(destination);
    *destination = result;
    return 1;
}

int extra_map_equal(const ExtraMap *left, const ExtraMap *right)
{
    if (!left || !right || left->count != right->count) return 0;
    for (size_t i = 0; i < left->count; ++i) {
        const ExtraField *item = &left->items[i];
        int found = 0;
        for (size_t j = 0; j < right->count; ++j) {
            const ExtraField *other = &right->items[j];
            if (item->key_len == other->key_len && item->value_len == other->value_len &&
                !memcmp(item->key, other->key, item->key_len) &&
                !memcmp(item->value, other->value, item->value_len)) { found = 1; break; }
        }
        if (!found) return 0;
    }
    return 1;
}

void extra_map_remove(ExtraMap *map, size_t index)
{
    if (!map || index >= map->count) return;
    free(map->items[index].key);
    free(map->items[index].value);
    if (index + 1 < map->count)
        memmove(&map->items[index], &map->items[index + 1], (map->count - index - 1) * sizeof(*map->items));
    map->count--;
}

void extra_map_free(ExtraMap *map)
{
    if (!map) return;
    while (map->count) extra_map_remove(map, map->count - 1);
    free(map->items);
    memset(map, 0, sizeof(*map));
}

#define EXTRA_FRAME_LIMIT (4u * 1024u * 1024u)
#define EXTRA_FRAME_FIELDS_LIMIT 4096u

static int frame_add(unsigned char *buffer, size_t *position, const void *data, size_t length)
{
    if (length > EXTRA_FRAME_LIMIT - *position) return 0;
    if (length) memcpy(buffer + *position, data, length);
    *position += length;
    return 1;
}

static int frame_add_size(unsigned char *buffer, size_t *position, size_t value)
{
    char number[32];
    int length = snprintf(number, sizeof(number), "%llu\n", (unsigned long long)value);
    return length > 0 && (size_t)length < sizeof(number) && frame_add(buffer, position, number, (size_t)length);
}

int extra_frame_encode(const char *base, size_t base_len, int replace, const ExtraMap *map,
                       unsigned char **out, size_t *out_len)
{
    if (!out || !out_len || !map || (!base && base_len) || map->count > EXTRA_FRAME_FIELDS_LIMIT) return 0;
    unsigned char *buffer = malloc(EXTRA_FRAME_LIMIT);
    if (!buffer) return 0;
    size_t pos = 0;
    if (!frame_add(buffer, &pos, "QSR1\n", 5) || !frame_add_size(buffer, &pos, base_len) ||
        !frame_add(buffer, &pos, base, base_len) || !frame_add(buffer, &pos, replace ? "R\n" : "K\n", 2)) goto fail;
    if (replace) {
        if (!frame_add_size(buffer, &pos, map->count)) goto fail;
        for (size_t i = 0; i < map->count; ++i) {
            const ExtraField *item = &map->items[i];
            if (!frame_add_size(buffer, &pos, item->key_len) || !frame_add(buffer, &pos, item->key, item->key_len) ||
                !frame_add_size(buffer, &pos, item->value_len) || !frame_add(buffer, &pos, item->value, item->value_len)) goto fail;
        }
    }
    *out = buffer;
    *out_len = pos;
    return 1;
fail:
    free(buffer);
    return 0;
}

int extra_frame_encode_resolution(const char *base, size_t base_len, int replace, const ExtraMap *map,
                                  const char *conflict, size_t conflict_len, const uint32_t *choices,
                                  size_t count, unsigned char **out, size_t *out_len)
{
    if (!conflict || !conflict_len || !choices || !count || count > EXTRA_FRAME_FIELDS_LIMIT || !out || !out_len)
        return 0;
    unsigned char *buffer = NULL;
    size_t pos = 0;
    if (!extra_frame_encode(base, base_len, replace, map, &buffer, &pos)) return 0;
    buffer[3] = '2';
    if (!frame_add_size(buffer, &pos, conflict_len) || !frame_add(buffer, &pos, conflict, conflict_len) ||
        !frame_add_size(buffer, &pos, count)) goto fail;
    for (size_t i = 0; i < count; ++i) {
        if (choices[i] == 1) {
            if (!frame_add(buffer, &pos, "theirs\n", 7)) goto fail;
        } else if (choices[i] == 2) {
            if (!frame_add(buffer, &pos, "mine\n", 5)) goto fail;
        } else goto fail;
    }
    *out = buffer;
    *out_len = pos;
    return 1;
fail:
    free(buffer);
    return 0;
}

static int frame_read_size(const unsigned char *bytes, size_t length, size_t *position, size_t *value)
{
    size_t n = 0, digits = 0;
    while (*position < length && bytes[*position] >= '0' && bytes[*position] <= '9') {
        unsigned digit = (unsigned)(bytes[(*position)++] - '0');
        if (n > (EXTRA_FRAME_LIMIT - digit) / 10) return 0;
        n = n * 10 + digit;
        digits++;
    }
    if (!digits || *position >= length || bytes[(*position)++] != '\n') return 0;
    *value = n;
    return 1;
}

int extra_frame_decode(const unsigned char *bytes, size_t length, char **base, size_t *base_len,
                       int *replace, ExtraMap *map)
{
    if (!bytes || length > EXTRA_FRAME_LIMIT || length < 5 || !base || !base_len || !replace || !map || memcmp(bytes, "QSR1\n", 5)) return 0;
    size_t pos = 5, n = 0;
    if (!frame_read_size(bytes, length, &pos, &n) || n > length - pos) return 0;
    char *new_base = copy_bytes((const char *)bytes + pos, n);
    if (!new_base) return 0;
    size_t new_base_len = n;
    pos += n;
    if (length - pos < 2 || bytes[pos + 1] != '\n' || (bytes[pos] != 'R' && bytes[pos] != 'K')) { free(new_base); return 0; }
    int new_replace = bytes[pos] == 'R';
    pos += 2;
    ExtraMap result = {0};
    if (new_replace) {
        size_t count = 0;
        if (!frame_read_size(bytes, length, &pos, &count) || count > EXTRA_FRAME_FIELDS_LIMIT) goto fail;
        for (size_t i = 0; i < count; ++i) {
            size_t key_len = 0, value_len = 0;
            if (!frame_read_size(bytes, length, &pos, &key_len) || key_len > length - pos) goto fail;
            const char *key = (const char *)bytes + pos;
            pos += key_len;
            if (!frame_read_size(bytes, length, &pos, &value_len) || value_len > length - pos) goto fail;
            const char *value = (const char *)bytes + pos;
            pos += value_len;
            if (!extra_map_append(&result, key, key_len, value, value_len)) goto fail;
        }
    }
    if (pos != length) goto fail;
    *base = new_base;
    *base_len = new_base_len;
    *replace = new_replace;
    extra_map_free(map);
    *map = result;
    return 1;
fail:
    free(new_base);
    extra_map_free(&result);
    return 0;
}
