/* VLC 3 的樹外建置（MinGW-w64）：VLC 自己建置時由 configure 產生的 config.h 會先定義這些 HAVE_*，
 * 再引入 vlc_fixups.h。這裡只列 MinGW-w64 本來就有的功能，其餘交給 vlc_fixups.h 的替代宣告。 */
#ifndef KARASTELLA_VLC_CONFIG_H
#define KARASTELLA_VLC_CONFIG_H
#define HAVE_LLDIV 1
#define HAVE_MAX_ALIGN_T 1
#define HAVE_STRUCT_POLLFD 1
#define HAVE_POLL 1
#define HAVE_STRUCT_TIMESPEC 1
#define HAVE_GETENV 1
#define HAVE_SWAB 1
#define HAVE_GETPID 1
#define HAVE_NANF 1
#define HAVE_SINCOS 1
#include <winsock2.h>
/* vlc_threads.h 的 vlc_poll 會呼叫 poll（這個模組沒有用到） */
static inline int poll(struct pollfd *fds, unsigned n, int timeout)
{
    return WSAPoll((LPWSAPOLLFD)fds, n, timeout);
}
#include <vlc_fixups.h>
#endif
