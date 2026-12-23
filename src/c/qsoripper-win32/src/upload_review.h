#ifndef QSORIPPER_UPLOAD_REVIEW_H
#define QSORIPPER_UPLOAD_REVIEW_H

#include <windows.h>
#include <stddef.h>

typedef struct {
    const wchar_t *label;
    int provider;
    int state;
} UploadReviewItem;

typedef struct {
    size_t selected;
    int action;
    wchar_t qrz_logid[1025];
} UploadReviewChoice;

int upload_review_validate(const UploadReviewItem *item, int action, const wchar_t *logid);
int upload_review_show(HWND owner, const UploadReviewItem *items, size_t count, UploadReviewChoice *choice);

#endif
