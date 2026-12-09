/* Minimal JSON value extractor for QsoRipper Win32.
 * Key lookup is limited to the outer object. Arrays must contain objects.
 * This is not a full JSON parser.
 */
#ifndef JSON_PARSER_H
#define JSON_PARSER_H

#include <stddef.h>

/* Returns a decoded value or NULL. Caller must free the returned string. */
char *json_get_string(const char *json, const char *key);

/* Returns an object value or NULL. Caller must free the returned string. */
char *json_get_object(const char *json, const char *key);

/* Returns an array value or NULL. Caller must free the returned string. */
char *json_get_array(const char *json, const char *key);

/* Finds "key": <number> and returns the double value, or dflt if not found. */
double json_get_double(const char *json, const char *key, double dflt);

/* Finds "key": <int> and returns the int value, or dflt if not found. */
int json_get_int(const char *json, const char *key, int dflt);

/* Returns a pointer into json at the start of the nth object in the first
   array found. Returns NULL if not found. Does NOT allocate. */
const char *json_array_nth(const char *json, int n);

/* Extracts the object starting at 'start' (must point at '{').
   Returns a malloc'd string with the object, or NULL. Caller must free(). */
char *json_extract_object(const char *start);

#endif /* JSON_PARSER_H */
