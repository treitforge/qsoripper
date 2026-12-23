#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "extra_fields.h"

int main(void)
{
    ExtraMap map = {0}, copy = {0};
    static const char value[] = "  alpha\r\nOTHER=雪\n  ";
    if (!extra_map_append(&map, "APP_A", 5, value, sizeof(value) - 1)) return 1;
    if (!extra_map_append(&map, "EMPTY", 5, "", 0)) return 2;
    if (!extra_map_clone(&copy, &map)) return 3;
    if (!extra_map_replace(&copy, 1, "EMPTY", 5, "x", 1)) return 4;
    if (map.items[1].value_len != 0 || copy.items[1].value_len != 1) return 5;
    if (map.items[0].value_len != sizeof(value) - 1 || memcmp(map.items[0].value, value, sizeof(value) - 1)) return 6;
    {
        unsigned char *frame = NULL;
        size_t length = 0, base_len = 0;
        char *base = NULL;
        int replace = 0;
        ExtraMap decoded = {0};
        if (!extra_frame_encode("{}", 2, 1, &map, &frame, &length)) return 11;
        if (!extra_frame_decode(frame, length, &base, &base_len, &replace, &decoded)) return 12;
        if (base_len != 2 || memcmp(base, "{}", 2) || !replace || !extra_map_equal(&map, &decoded)) return 13;
        if (extra_frame_decode(frame, length - 1, &base, &base_len, &replace, &decoded)) return 14;
        free(base);
        free(frame);
        extra_map_free(&decoded);
    }
    {
        unsigned char *frame = NULL;
        size_t length = 0;
        const uint32_t choices[] = { 2, 1 };
        static const char expected[] = "QSR2\n2\n{}K\n2\n{}2\nmine\ntheirs\n";
        if (!extra_frame_encode_resolution("{}", 2, 0, &map, "{}", 2, choices, 2, &frame, &length)) return 15;
        if (length != sizeof(expected) - 1 || memcmp(frame, expected, length)) return 16;
        free(frame);
        const uint32_t invalid[] = { 0 };
        if (extra_frame_encode_resolution("{}", 2, 0, &map, "{}", 2, invalid, 1, &frame, &length)) return 17;
    }
    {
        char large[4096];
        memset(large, 'x', sizeof(large));
        large[15] = '\0';
        if (!extra_map_append(&map, "APP_BINARY", 10, large, sizeof(large))) return 8;
        if (!extra_map_clone(&copy, &map)) return 9;
        if (copy.items[2].value_len != sizeof(large) || memcmp(copy.items[2].value, large, sizeof(large))) return 10;
        extra_map_remove(&map, 2);
        extra_map_remove(&copy, 2);
    }
    extra_map_remove(&copy, 0);
    if (copy.count != 1 || map.count != 2) return 7;
    extra_map_free(&copy);
    extra_map_free(&map);
    puts("PASS: structured extra field model");
    return 0;
}
