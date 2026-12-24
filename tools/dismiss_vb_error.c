/* Optional Wine test helper. Run only in the scratch prefix after the
 * msgbox trace has identified a VB run-time error. IDOK lets VB flush
 * its event files on exit. No SRIM code or input files are changed.
 *
 * x86_64-w64-mingw32-gcc -Os dismiss_vb_error.c -o dismiss.exe -luser32
 */
#ifdef SRIM_NO_CRT
/* Also build with clang --target=x86_64-pc-windows-msvc and lld-link
 * /entry:mainCRTStartup /subsystem:console /nodefaultlib user32.lib. */
typedef void *HWND;
__declspec(dllimport) HWND FindWindowA(const char *, const char *);
__declspec(dllimport) int PostMessageA(HWND, unsigned, unsigned long long, long long);
__declspec(dllimport) int IsWindowVisible(HWND);
#define WM_COMMAND 0x0111
#define IDOK 1
#define main mainCRTStartup
#else
#include <windows.h>
#endif

int main(void) {
    HWND dialog = FindWindowA("#32770", 0);
    if (!dialog || !IsWindowVisible(dialog))
        return 2;
    return !PostMessageA(dialog, WM_COMMAND, IDOK, 0);
}
