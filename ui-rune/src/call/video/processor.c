// VA-API's video processing engine can scale a camera and convert its
// colours in one pass. Both surfaces live in host memory. Reading a
// discrete card's tiled output back with vaGetImage is prohibitively slow.
#include <dlfcn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <va/va.h>
#include <va/va_drm.h>

// The desktop archive also runs on machines without libva or a VA driver.
#define VA_FUNCTIONS(X) \
    X(vaGetDisplayDRM) X(vaInitialize) X(vaTerminate) X(vaCreateConfig) \
    X(vaCreateContext) X(vaCreateSurfaces) X(vaCreateBuffer) X(vaDestroyBuffer) \
    X(vaBeginPicture) X(vaRenderPicture) X(vaEndPicture) X(vaSyncSurface)

struct plane {
    VASurfaceID id;
    uint8_t *data;
    unsigned pitch;
};

struct processor {
    void *library;
#define FIELD(fn) __typeof__(&fn) fn;
    VA_FUNCTIONS(FIELD)
#undef FIELD
    VADisplay display;
    VAContextID context;
    struct plane nv12, rgba;
    VARectangle crop, output;
    unsigned width, height;
};

// vaTerminate releases the context, config and surfaces before we free
// their backing storage. The caller owns the DRM file descriptor.
void teams_vpp_close(struct processor *p) {
    if (p->display) p->vaTerminate(p->display);
    free(p->nv12.data);
    free(p->rgba.data);
    if (p->library) dlclose(p->library);
    free(p);
}

static int surface(struct processor *p, struct plane *s, unsigned w, unsigned h, int rgb) {
    unsigned pitch = ((rgb ? 4*w : w) + 63) & ~63u;
    unsigned size = ((rgb ? pitch*h : pitch*h*3/2) + 4095) & ~4095u;
    s->data = aligned_alloc(4096, size);
    if (!s->data) return 0;
    memset(s->data, 0, size);
    s->pitch = pitch;
    uintptr_t address = (uintptr_t)s->data;
    VASurfaceAttribExternalBuffers ext = {
        .pixel_format = rgb ? VA_FOURCC_RGBA : VA_FOURCC_NV12,
        .width = w, .height = h, .data_size = size,
        .num_planes = rgb ? 1 : 2, .pitches = {pitch, pitch}, .offsets = {0, pitch*h},
        .buffers = &address, .num_buffers = 1,
    };
    VASurfaceAttrib attrs[] = {
        { VASurfaceAttribPixelFormat, VA_SURFACE_ATTRIB_SETTABLE,
          { VAGenericValueTypeInteger, {.i = ext.pixel_format} } },
        { VASurfaceAttribMemoryType, VA_SURFACE_ATTRIB_SETTABLE,
          { VAGenericValueTypeInteger, {.i = VA_SURFACE_ATTRIB_MEM_TYPE_USER_PTR} } },
        { VASurfaceAttribExternalBufferDescriptor, VA_SURFACE_ATTRIB_SETTABLE,
          { VAGenericValueTypePointer, {.p = &ext} } },
    };
    unsigned format = rgb ? VA_RT_FORMAT_RGB32 : VA_RT_FORMAT_YUV420;
    return p->vaCreateSurfaces(p->display, format, w, h, &s->id, 1, attrs, 3) == VA_STATUS_SUCCESS;
}

struct processor *teams_vpp_open(int fd, unsigned w, unsigned h, unsigned tw, unsigned th) {
    if (w < 2 || h < 2 || (w | h) & 1 || w > 4096 || h > 4096 ||
        tw < 2 || th < 2 || tw > 4096 || th > 4096) return NULL;
    struct processor *p = calloc(1, sizeof(*p));
    if (!p) return NULL;
    p->library = dlopen("libva-drm.so.2", RTLD_NOW | RTLD_LOCAL);
    if (!p->library) goto fail;
#define LOAD(fn) if (!(p->fn = dlsym(p->library, #fn))) goto fail;
    VA_FUNCTIONS(LOAD)
#undef LOAD
    int major, minor;
    VAConfigID config;
    p->display = p->vaGetDisplayDRM(fd);
    if (!p->display || p->vaInitialize(p->display, &major, &minor) != VA_STATUS_SUCCESS ||
        p->vaCreateConfig(p->display, VAProfileNone, VAEntrypointVideoProc, NULL, 0, &config) != VA_STATUS_SUCCESS ||
        !surface(p, &p->nv12, w, h, 0) || !surface(p, &p->rgba, tw, th, 1) ||
        p->vaCreateContext(p->display, config, w, h, VA_PROGRESSIVE, &p->rgba.id, 1, &p->context) != VA_STATUS_SUCCESS)
        goto fail;
    // SurfaceFit::Fill, centred on a 4:2:0 chroma boundary.
    unsigned cw = w*th > h*tw ? ((h*tw + th) / th) & ~1u : w;
    unsigned ch = w*th < h*tw ? ((w*th + tw) / tw) & ~1u : h;
    if (!cw || !ch) goto fail;
    p->crop = (VARectangle){ ((w-cw)/2) & ~1u, ((h-ch)/2) & ~1u, cw, ch };
    p->output = (VARectangle){ 0, 0, tw, th };
    p->width = w;
    p->height = h;
    return p;
fail:
    teams_vpp_close(p);
    return NULL;
}

// Tight I420 in, tight RGBA out. The caller checks the four slice lengths.
int teams_vpp_frame(struct processor *p, const uint8_t *y, const uint8_t *u, const uint8_t *v,
                    uint8_t *out, int hd) {
    unsigned w = p->width, h = p->height, stride = p->nv12.pitch;
    for (unsigned i = 0; i < h; ++i)
        memcpy(p->nv12.data + i*stride, y + i*w, w);
    for (unsigned i = 0; i < h/2; ++i) {
        uint8_t *uv = p->nv12.data + (h+i)*stride;
        for (unsigned x = 0; x < w/2; ++x) {
            uv[2*x] = u[i*(w/2)+x];
            uv[2*x+1] = v[i*(w/2)+x];
        }
    }
    VAProcPipelineParameterBuffer params = {
        .surface = p->nv12.id, .surface_region = &p->crop, .output_region = &p->output,
        .surface_color_standard = hd ? VAProcColorStandardBT709 : VAProcColorStandardBT601,
        .output_color_standard = VAProcColorStandardSRGB, .filter_flags = VA_FILTER_SCALING_HQ,
    };
    VABufferID buffer;
    VADisplay d = p->display;
    VAContextID ctx = p->context;
    VAStatus status = p->vaCreateBuffer(d, ctx, VAProcPipelineParameterBufferType, sizeof(params), 1, &params, &buffer);
    if (status != VA_STATUS_SUCCESS) return status;
    status = p->vaBeginPicture(d, ctx, p->rgba.id);
    if (status == VA_STATUS_SUCCESS) status = p->vaRenderPicture(d, ctx, &buffer, 1);
    if (status == VA_STATUS_SUCCESS) status = p->vaEndPicture(d, ctx);
    p->vaDestroyBuffer(d, buffer);
    if (status == VA_STATUS_SUCCESS) status = p->vaSyncSurface(d, p->rgba.id);
    if (status != VA_STATUS_SUCCESS) return status;
    unsigned row = p->output.width*4;
    for (unsigned i = 0; i < p->output.height; ++i)
        memcpy(out + i*row, p->rgba.data + i*p->rgba.pitch, row);
    return VA_STATUS_SUCCESS;
}
