/* Reads "bits-hex single mask" lines and prints number(), cstr() and
 * str_value() of the reference writer. Build with -DWRITER='"/path/writer.c"'. */
#define main writer_main
#include WRITER
#undef main

int main(void) {
    char row[1024];
    while (fgets(row, sizeof row, stdin)) {
        row[strcspn(row, "\n")] = 0;
        char *end;
        uint64_t raw = strtoull(row, &end, 16);
        int single = end[1] == '1';
        const char *mask = end + 3;
        double v;
        memcpy(&v, &raw, sizeof v);
        printf("%016" PRIx64 "\t%d\t%s\t%s\t%s\t%s\n", raw, single, mask, number(v, mask), cstr(v, single), str_value(v, single));
    }
}
