/*
 * shim_avif.c - libavif integration through the public C API (avif/avif.h) backed by static
 * libaom (encode + decode). Upstream: AOMediaCodec/libavif + aomedia/aom.
 */
#include "io_shim.h"

#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <avif/avif.h>

const char *shim_avif_version(void) { return avifVersion(); }

void shim_avif_codec_versions(char *buf, size_t len) {
    char tmp[256];
    avifCodecVersions(tmp);
    snprintf(buf, len, "%s", tmp);
}

static void set_avif_err(char *err, const char *what, avifResult res, const avifDiagnostics *diag) {
    char msg[512];
    if (diag && diag->error[0] != '\0') {
        snprintf(msg, sizeof(msg), "%s: %s (%s)", what, avifResultToString(res), diag->error);
    } else {
        snprintf(msg, sizeof(msg), "%s: %s", what, avifResultToString(res));
    }
    io_set_err(err, msg);
}

static int map_avif_err(avifResult res) {
    switch (res) {
    case AVIF_RESULT_OUT_OF_MEMORY: return IO_ERR_OOM;
    case AVIF_RESULT_INVALID_FTYP:
    case AVIF_RESULT_BMFF_PARSE_FAILED:
    case AVIF_RESULT_TRUNCATED_DATA:
    case AVIF_RESULT_DECODE_COLOR_FAILED:
    case AVIF_RESULT_DECODE_ALPHA_FAILED:
    case AVIF_RESULT_MISSING_IMAGE_ITEM: return IO_ERR_CORRUPT;
    case AVIF_RESULT_UNSUPPORTED_DEPTH:
    case AVIF_RESULT_NOT_IMPLEMENTED: return IO_ERR_UNSUPPORTED;
    default: return IO_ERR_GENERIC;
    }
}

/* Inverse of libavif's EXIF -> irot/imir mapping (ISO/IEC 23008-12). */
static int irot_imir_to_exif(const avifImage *img) {
    int has_irot = (img->transformFlags & AVIF_TRANSFORM_IROT) && (img->irot.angle != 0);
    int has_imir = (img->transformFlags & AVIF_TRANSFORM_IMIR) != 0;
    if (!has_irot) {
        if (!has_imir) return 1;
        return (img->imir.axis == 0) ? 4 : 2;
    }
    if (img->irot.angle == 1) {
        if (!has_imir) return 8;
        return (img->imir.axis == 0) ? 5 : 7;
    }
    if (img->irot.angle == 2) {
        if (!has_imir) return 3;
        return (img->imir.axis == 0) ? 2 : 4;
    }
    if (!has_imir) return 6;
    return (img->imir.axis == 0) ? 7 : 5;
}

int shim_avif_encode(const io_image *in, const avif_params *p, io_buffer *out, char *err) {
    memset(out, 0, sizeof(*out));
    if (in->is_cmyk) {
        io_set_err(err, "CMYK sources cannot be converted to AVIF");
        return IO_ERR_UNSUPPORTED;
    }
    if ((in->bit_depth != 8 && in->bit_depth != 16) || in->channels < 1 || in->channels > 4) {
        io_set_err(err, "AVIF encoder requires 8/16-bit gray, gray+alpha, RGB or RGBA input");
        return IO_ERR_UNSUPPORTED;
    }
    int rc = IO_ERR_GENERIC;
    avifImage *image = NULL;
    avifEncoder *enc = NULL;
    avifRWData raw = AVIF_DATA_EMPTY;

    int is_gray = (in->channels <= 2);
    uint32_t depth = (in->bit_depth == 8) ? 8 : 10;
    avifPixelFormat yuv_fmt =
        is_gray ? AVIF_PIXEL_FORMAT_YUV400 : (p->lossless ? AVIF_PIXEL_FORMAT_YUV444 : AVIF_PIXEL_FORMAT_YUV420);

    image = avifImageCreate(in->width, in->height, depth, yuv_fmt);
    if (!image) {
        io_set_err(err, "avifImageCreate failed");
        return IO_ERR_OOM;
    }

    image->yuvRange = AVIF_RANGE_FULL;
    if (in->icc.len > 0) {
        avifResult res = avifImageSetProfileICC(image, in->icc.data, in->icc.len);
        if (res != AVIF_RESULT_OK) {
            set_avif_err(err, "avifImageSetProfileICC", res, NULL);
            rc = map_avif_err(res);
            goto done;
        }
        image->colorPrimaries = AVIF_COLOR_PRIMARIES_UNSPECIFIED;
        image->transferCharacteristics = AVIF_TRANSFER_CHARACTERISTICS_UNSPECIFIED;
    } else {
        image->colorPrimaries = AVIF_COLOR_PRIMARIES_SRGB;
        image->transferCharacteristics = AVIF_TRANSFER_CHARACTERISTICS_SRGB;
    }
    /* AV1 requires 4:4:4 for IDENTITY matrix; monochrome YUV400 carries exact luma directly. */
    image->matrixCoefficients =
        (p->lossless && !is_gray) ? AVIF_MATRIX_COEFFICIENTS_IDENTITY : AVIF_MATRIX_COEFFICIENTS_BT601;

    avifRGBImage rgb;
    avifRGBImageSetDefaults(&rgb, image);
    rgb.depth = in->bit_depth;
    rgb.format = (in->channels == 1)   ? AVIF_RGB_FORMAT_GRAY
                 : (in->channels == 2) ? AVIF_RGB_FORMAT_GRAYA
                 : (in->channels == 3) ? AVIF_RGB_FORMAT_RGB
                                       : AVIF_RGB_FORMAT_RGBA;
    rgb.alphaPremultiplied = AVIF_FALSE;
    rgb.pixels = in->pixels;
    rgb.rowBytes = in->width * in->channels * (in->bit_depth / 8);

    avifResult res = avifImageRGBToYUV(image, &rgb);
    if (res != AVIF_RESULT_OK) {
        set_avif_err(err, "avifImageRGBToYUV", res, NULL);
        rc = map_avif_err(res);
        goto done;
    }

    if (p->store_metadata) {
        if (in->exif.len > 0) {
            res = avifImageSetMetadataExif(image, in->exif.data, in->exif.len);
            if (res != AVIF_RESULT_OK) {
                set_avif_err(err, "avifImageSetMetadataExif", res, NULL);
                rc = map_avif_err(res);
                goto done;
            }
        }
        if (in->xmp.len > 0) {
            res = avifImageSetMetadataXMP(image, in->xmp.data, in->xmp.len);
            if (res != AVIF_RESULT_OK) {
                set_avif_err(err, "avifImageSetMetadataXMP", res, NULL);
                rc = map_avif_err(res);
                goto done;
            }
        }
    }

    enc = avifEncoderCreate();
    if (!enc) {
        io_set_err(err, "avifEncoderCreate failed");
        rc = IO_ERR_OOM;
        goto done;
    }
    enc->codecChoice = AVIF_CODEC_CHOICE_AOM;
    enc->maxThreads = (p->threads > 0) ? p->threads : 1;
    enc->speed = p->speed;
    enc->quality = p->lossless ? AVIF_QUALITY_LOSSLESS : p->quality;
    enc->qualityAlpha = p->lossless ? AVIF_QUALITY_LOSSLESS : p->alpha_quality;
    enc->autoTiling = (enc->maxThreads > 1) ? AVIF_TRUE : AVIF_FALSE;

    res = avifEncoderWrite(enc, image, &raw);
    if (res != AVIF_RESULT_OK) {
        set_avif_err(err, "avifEncoderWrite", res, &enc->diag);
        rc = map_avif_err(res);
        goto done;
    }
    if (io_buffer_set(out, raw.data, raw.size) != 0) {
        io_set_err(err, "out of memory");
        rc = IO_ERR_OOM;
        goto done;
    }
    rc = IO_OK;
done:
    avifRWDataFree(&raw);
    if (enc) avifEncoderDestroy(enc);
    if (image) avifImageDestroy(image);
    return rc;
}

int shim_avif_decode(const uint8_t *data, size_t len, uint64_t max_pixels, int threads,
                     int *orientation_out, io_image *out, char *err) {
    memset(out, 0, sizeof(*out));
    if (orientation_out) *orientation_out = 1;
    int rc = IO_ERR_GENERIC;

    avifDecoder *dec = avifDecoderCreate();
    if (!dec) {
        io_set_err(err, "avifDecoderCreate failed");
        return IO_ERR_OOM;
    }
    dec->codecChoice = AVIF_CODEC_CHOICE_AOM;
    dec->maxThreads = (threads > 0) ? threads : 1;
    /* Relax strictness for real-world web AVIFs missing optional pixi/alpha ispe boxes. */
    dec->strictFlags = AVIF_STRICT_DISABLED;
    dec->imageSizeLimit = (max_pixels > (uint64_t)UINT32_MAX)
                              ? UINT32_MAX
                              : (uint32_t)(max_pixels > 0 ? max_pixels : 1);
    dec->imageDimensionLimit = 0;

    avifResult res = avifDecoderSetIOMemory(dec, data, len);
    if (res != AVIF_RESULT_OK) {
        set_avif_err(err, "avifDecoderSetIOMemory", res, &dec->diag);
        rc = map_avif_err(res);
        goto done;
    }
    res = avifDecoderParse(dec);
    if (res != AVIF_RESULT_OK) {
        set_avif_err(err, "avifDecoderParse", res, &dec->diag);
        rc = map_avif_err(res);
        goto done;
    }
    if (dec->imageCount > 1) {
        out->is_animated = 1;
        io_set_err(err, "animated AVIF is not supported (animation would be discarded)");
        rc = IO_ERR_UNSUPPORTED;
        goto done;
    }
    if (dec->image->width == 0 || dec->image->height == 0 ||
        (uint64_t)dec->image->width * (uint64_t)dec->image->height > max_pixels) {
        io_set_err(err, "image dimensions exceed the configured pixel limit");
        rc = IO_ERR_TOO_LARGE;
        goto done;
    }

    res = avifDecoderNextImage(dec);
    if (res != AVIF_RESULT_OK) {
        set_avif_err(err, "avifDecoderNextImage", res, &dec->diag);
        rc = map_avif_err(res);
        goto done;
    }

    const avifImage *img = dec->image;
    if (img->width == 0 || img->height == 0 ||
        (uint64_t)img->width * (uint64_t)img->height > max_pixels) {
        io_set_err(err, "image dimensions exceed the configured pixel limit");
        rc = IO_ERR_TOO_LARGE;
        goto done;
    }

    int is_gray = (img->yuvFormat == AVIF_PIXEL_FORMAT_YUV400);
    int has_alpha = (img->alphaPlane != NULL);
    uint32_t channels = (uint32_t)((is_gray ? 1 : 3) + (has_alpha ? 1 : 0));
    uint32_t out_depth = (img->depth > 8) ? 16 : 8;
    uint32_t bpc = out_depth / 8;

    uint64_t total_bytes = (uint64_t)img->width * (uint64_t)img->height * (uint64_t)channels * bpc;
    if (total_bytes == 0 || total_bytes > (uint64_t)SIZE_MAX) {
        io_set_err(err, "image dimensions overflow");
        rc = IO_ERR_TOO_LARGE;
        goto done;
    }

    out->pixels = (uint8_t *)malloc((size_t)total_bytes);
    if (!out->pixels) {
        io_set_err(err, "out of memory");
        rc = IO_ERR_OOM;
        goto done;
    }
    out->pixels_len = (size_t)total_bytes;
    out->width = img->width;
    out->height = img->height;
    out->channels = channels;
    out->bit_depth = out_depth;

    avifRGBImage rgb;
    avifRGBImageSetDefaults(&rgb, img);
    rgb.depth = out_depth;
    rgb.format = (channels == 1)   ? AVIF_RGB_FORMAT_GRAY
                 : (channels == 2) ? AVIF_RGB_FORMAT_GRAYA
                 : (channels == 3) ? AVIF_RGB_FORMAT_RGB
                                   : AVIF_RGB_FORMAT_RGBA;
    rgb.alphaPremultiplied = AVIF_FALSE;
    rgb.maxThreads = (threads > 0) ? threads : 1;
    rgb.pixels = out->pixels;
    rgb.rowBytes = img->width * channels * bpc;

    res = avifImageYUVToRGB(img, &rgb);
    if (res != AVIF_RESULT_OK) {
        set_avif_err(err, "avifImageYUVToRGB", res, &dec->diag);
        rc = map_avif_err(res);
        goto done;
    }

    if (img->icc.size > 0 && io_buffer_set(&out->icc, img->icc.data, img->icc.size) != 0) {
        io_set_err(err, "out of memory");
        rc = IO_ERR_OOM;
        goto done;
    }
    if (img->exif.size > 0) {
        size_t tiff_off = 0;
        const uint8_t *exif_ptr = img->exif.data;
        size_t exif_len = img->exif.size;
        if (avifGetExifTiffHeaderOffset(exif_ptr, exif_len, &tiff_off) == AVIF_RESULT_OK &&
            tiff_off < exif_len) {
            exif_ptr += tiff_off;
            exif_len -= tiff_off;
        }
        if (io_buffer_set(&out->exif, exif_ptr, exif_len) != 0) {
            io_set_err(err, "out of memory");
            rc = IO_ERR_OOM;
            goto done;
        }
    }
    if (img->xmp.size > 0 && io_buffer_set(&out->xmp, img->xmp.data, img->xmp.size) != 0) {
        io_set_err(err, "out of memory");
        rc = IO_ERR_OOM;
        goto done;
    }
    if (orientation_out) *orientation_out = irot_imir_to_exif(img);

    rc = IO_OK;
done:
    if (dec) avifDecoderDestroy(dec);
    if (rc != IO_OK) io_image_release(out);
    return rc;
}
