/* SPDX-License-Identifier: AGPL-3.0-only
   See LICENSE_ADDITIONAL_TERMS for the copies placed on installed machines. */
/* WinPE operations that do not require PowerShell or any optional WinPE component. */

#define WIN32_LEAN_AND_MEAN
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0603
#endif

#include <windows.h>
#include <winioctl.h>
#include <winhttp.h>
#include <wincrypt.h>
#include <bcrypt.h>
#include <sddl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

static int serial_character(unsigned int value)
{
    return (value >= 'a' && value <= 'z') || (value >= 'A' && value <= 'Z') ||
           (value >= '0' && value <= '9') || value == '.' || value == '_' || value == '-';
}

static unsigned int upper_ascii(unsigned int value)
{
    if (value >= 'a' && value <= 'z')
        return value - 'a' + 'A';
    return value;
}

static int serial_matches(const char *detected, size_t length, const wchar_t *expected)
{
    const char *end = memchr(detected, '\0', length);
    if (end == NULL)
        return 0;
    while (detected < end && *detected == ' ')
        ++detected;
    while (detected < end && end[-1] == ' ')
        --end;
    if ((size_t)(end - detected) != wcslen(expected))
        return 0;
    for (; detected < end; ++detected, ++expected) {
        if (upper_ascii((unsigned char)*detected) != upper_ascii(*expected))
            return 0;
    }
    return 1;
}

/* The placeholders that the inventory ignores: they name no disk. */
static int serial_blank(const char *detected, size_t length)
{
    static const char *const placeholders[] = {
        "", "0", "UNKNOWN", "N/A", "NA", "NONE", "NULL", "DEFAULT", "NOT AVAILABLE"};
    const char *end = memchr(detected, '\0', length);
    if (end == NULL)
        return 0;
    while (detected < end && *detected == ' ')
        ++detected;
    while (detected < end && end[-1] == ' ')
        --end;
    for (size_t index = 0; index < sizeof(placeholders) / sizeof(*placeholders); ++index) {
        const char *word = placeholders[index];
        const char *character = detected;
        while (*word && character < end &&
               upper_ascii((unsigned char)*character) == (unsigned int)(unsigned char)*word) {
            ++word;
            ++character;
        }
        if (!*word && character == end)
            return 1;
    }
    return 0;
}

static int parse_hex(const wchar_t *input, unsigned char *expected, size_t length)
{
    if (wcslen(input) != length * 2)
        return 0;
    for (size_t index = 0; index < length * 2; ++index) {
        unsigned int character = upper_ascii(input[index]);
        unsigned int digit;
        if (character >= '0' && character <= '9')
            digit = character - '0';
        else if (character >= 'A' && character <= 'F')
            digit = character - 'A' + 10;
        else
            return 0;
        if (index % 2 == 0)
            expected[index / 2] = (unsigned char)(digit << 4);
        else
            expected[index / 2] |= (unsigned char)digit;
    }
    return 1;
}

/* With no expected value: whether the disk carries a unique identifier of its own. */
static int naa_matches(HANDLE disk, const unsigned char *expected)
{
    union {
        STORAGE_DEVICE_ID_DESCRIPTOR descriptor;
        unsigned char bytes[4096];
    } result = {0};
    STORAGE_PROPERTY_QUERY query = { StorageDeviceIdProperty, PropertyStandardQuery, {0} };
    DWORD size = 0;
    const size_t header = FIELD_OFFSET(STORAGE_IDENTIFIER, Identifier);
    size_t offset = FIELD_OFFSET(STORAGE_DEVICE_ID_DESCRIPTOR, Identifiers);
    if (!DeviceIoControl(disk, IOCTL_STORAGE_QUERY_PROPERTY, &query, sizeof(query),
                         result.bytes, sizeof(result.bytes), &size, NULL) ||
        size < offset || size > sizeof(result.bytes) || result.descriptor.Size > size)
        return 0;
    size = result.descriptor.Size;
    for (DWORD index = 0; index < result.descriptor.NumberOfIdentifiers; ++index) {
        if (offset > size || size - offset < header)
            return 0;
        STORAGE_IDENTIFIER identifier;
        memcpy(&identifier, result.bytes + offset, header);
        if (identifier.IdentifierSize > size - offset - header)
            return 0;
        if (identifier.Association == StorageIdAssocDevice &&
            (expected == NULL
                 ? identifier.Type == StorageIdTypeEUI64 || identifier.Type == StorageIdTypeFCPHName ||
                       (int)identifier.Type == 8 /* SCSI name string */
                 : identifier.Type == StorageIdTypeFCPHName &&
                       identifier.CodeSet == StorageIdCodeSetBinary && identifier.IdentifierSize == 16 &&
                       memcmp(result.bytes + offset + header, expected, 16) == 0))
            return 1;
        if (identifier.NextOffset < header + identifier.IdentifierSize ||
            identifier.NextOffset > size - offset)
            return 0;
        offset += identifier.NextOffset;
    }
    return 0;
}

/* Bytes of a fixed and writable disk, zero otherwise. */
static uint64_t writable_capacity(HANDLE disk, const STORAGE_DEVICE_DESCRIPTOR *descriptor)
{
    DWORD unused = 0;
    GET_LENGTH_INFORMATION capacity;
    if (descriptor->RemovableMedia ||
        !DeviceIoControl(disk, IOCTL_DISK_IS_WRITABLE, NULL, 0, NULL, 0, &unused, NULL) ||
        !DeviceIoControl(disk, IOCTL_DISK_GET_LENGTH_INFO, NULL, 0, &capacity, sizeof(capacity),
                         &unused, NULL) ||
        unused != sizeof(capacity) || capacity.Length.QuadPart <= 0)
        return 0;
    return (uint64_t)capacity.Length.QuadPart;
}

static int locate_disk(const wchar_t *expected, uint64_t minimum)
{
    size_t length = wcslen(expected);
    if (length == 0 || length > 128)
        return 1;
    for (size_t index = 0; index < length; ++index) {
        if (!serial_character(expected[index]))
            return 1;
    }

    /* Linux reports the full NAA identifier as the serial on Hyper-V SCSI disks. */
    unsigned char naa[16];
    int has_naa = expected[0] == L'6' && parse_hex(expected, naa, sizeof(naa));
    int found = -1;
    for (unsigned int number = 0; number < 256; ++number) {
        wchar_t path[64];
        swprintf(path, sizeof(path) / sizeof(*path), L"\\\\.\\PhysicalDrive%u", number);
        HANDLE disk = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                                  OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
        if (disk == INVALID_HANDLE_VALUE)
            continue;
        union {
            STORAGE_DEVICE_DESCRIPTOR descriptor;
            unsigned char bytes[4096];
        } result = {0};
        STORAGE_PROPERTY_QUERY query = { StorageDeviceProperty, PropertyStandardQuery, {0} };
        DWORD size = 0;
        BOOL queried = DeviceIoControl(disk, IOCTL_STORAGE_QUERY_PROPERTY, &query, sizeof(query),
                                     result.bytes, sizeof(result.bytes), &size, NULL);
        DWORD offset = result.descriptor.SerialNumberOffset;
        if (queried && size >= FIELD_OFFSET(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties) &&
            size <= sizeof(result.bytes) &&
            ((offset >= FIELD_OFFSET(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties) && offset < size &&
              serial_matches((const char *)result.bytes + offset, size - offset, expected)) ||
             (has_naa && naa_matches(disk, naa)))) {
            uint64_t capacity = writable_capacity(disk, &result.descriptor);
            CloseHandle(disk);
            if (found >= 0 || capacity == 0 || capacity < minimum)
                return 1;
            found = (int)number;
        } else {
            CloseHandle(disk);
        }
    }
    if (found < 0)
        return 1;
    printf("%d\n", found);
    return 0;
}

/* The inventory found neither serial number nor identifier: only a disk that is still alone, of
 * the same size and still without either may be erased. Anything unreadable is a refusal. */
static int locate_sole_disk(uint64_t expected, uint64_t minimum)
{
    int found = -1;
    for (unsigned int number = 0; number < 256; ++number) {
        wchar_t path[64];
        swprintf(path, sizeof(path) / sizeof(*path), L"\\\\.\\PhysicalDrive%u", number);
        HANDLE disk = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                                  OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
        if (disk == INVALID_HANDLE_VALUE) {
            /* A disk that cannot be opened may be a second one. */
            if (GetLastError() != ERROR_FILE_NOT_FOUND)
                return 1;
            continue;
        }
        union {
            STORAGE_DEVICE_DESCRIPTOR descriptor;
            unsigned char bytes[4096];
        } result = {0};
        STORAGE_PROPERTY_QUERY query = { StorageDeviceProperty, PropertyStandardQuery, {0} };
        DWORD size = 0;
        BOOL queried = DeviceIoControl(disk, IOCTL_STORAGE_QUERY_PROPERTY, &query, sizeof(query),
                                       result.bytes, sizeof(result.bytes), &size, NULL);
        DWORD offset = result.descriptor.SerialNumberOffset;
        int accepted = found < 0 && queried &&
                       size >= FIELD_OFFSET(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties) &&
                       size <= sizeof(result.bytes) &&
                       (offset == 0 ||
                        (offset >= FIELD_OFFSET(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties) &&
                         offset < size &&
                         serial_blank((const char *)result.bytes + offset, size - offset))) &&
                       !naa_matches(disk, NULL) && expected >= minimum &&
                       writable_capacity(disk, &result.descriptor) == expected;
        CloseHandle(disk);
        if (!accepted)
            return 1;
        found = (int)number;
    }
    if (found < 0)
        return 1;
    printf("%d\n", found);
    return 0;
}

static int volume_on_disk(wchar_t drive, unsigned int disk_number)
{
    if (drive != L'S' && drive != L'W')
        return 1;
    wchar_t volume[] = L"\\\\.\\S:";
    volume[4] = drive;
    HANDLE handle = CreateFileW(volume, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                                OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (handle == INVALID_HANDLE_VALUE)
        return 1;
    VOLUME_DISK_EXTENTS extents;
    DWORD size = 0;
    BOOL valid = DeviceIoControl(handle, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, NULL, 0,
                                 &extents, sizeof(extents), &size, NULL);
    CloseHandle(handle);
    return valid && size == sizeof(extents) && extents.NumberOfDiskExtents == 1 &&
           extents.Extents[0].DiskNumber == disk_number ? 0 : 1;
}

static int parse_digits(const wchar_t *input, size_t limit, uint64_t *value)
{
    *value = 0;
    size_t digits = wcslen(input);
    if (digits == 0 || digits > limit)
        return 0;
    for (; *input; ++input) {
        if (*input < L'0' || *input > L'9')
            return 0;
        *value = *value * 10 + (uint64_t)(*input - L'0');
    }
    return *value > 0;
}

static int parse_size(const wchar_t *input, uint64_t *value)
{
    return parse_digits(input, 11, value) && *value <= UINT64_C(68719476736);
}

static int matches_certificate(HINTERNET request, const unsigned char *pin)
{
    PCCERT_CONTEXT certificate = NULL;
    DWORD length = sizeof(certificate);
    if (!WinHttpQueryOption(request, WINHTTP_OPTION_SERVER_CERT_CONTEXT, &certificate, &length)
        || !certificate)
        return 0;
    unsigned char digest[32];
    length = sizeof(digest);
    int matches = CryptHashCertificate2(BCRYPT_SHA256_ALGORITHM, 0, NULL,
                                        certificate->pbCertEncoded, certificate->cbCertEncoded,
                                        digest, &length)
        && length == sizeof(digest) && memcmp(digest, pin, sizeof(digest)) == 0;
    CertFreeCertificateContext(certificate);
    return matches;
}

static int protect_answer(const wchar_t *path)
{
    PSECURITY_DESCRIPTOR security = NULL;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
            L"D:P(A;;FA;;;SY)(A;;FA;;;BA)", SDDL_REVISION_1, &security, NULL))
        return 1;
    BOOL secured = SetFileSecurityW(path,
        DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, security);
    LocalFree(security);
    return secured ? 0 : 1;
}

struct script_trust {
    unsigned char coordinates[64];
    unsigned char nonce[32];
};

static int script_signature_valid(const struct script_trust *trust,
                                  unsigned char hash[32], unsigned char signature[64])
{
    struct {
        BCRYPT_ECCKEY_BLOB header;
        unsigned char coordinates[64];
    } blob = {{BCRYPT_ECDSA_PUBLIC_P256_MAGIC, 32}, {0}};
    BCRYPT_ALG_HANDLE algorithm = NULL;
    BCRYPT_KEY_HANDLE key = NULL;
    memcpy(blob.coordinates, trust->coordinates, sizeof(blob.coordinates));
    int valid = BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_ECDSA_P256_ALGORITHM, NULL, 0) >= 0
        && BCryptImportKeyPair(algorithm, NULL, BCRYPT_ECCPUBLIC_BLOB, &key,
                               (unsigned char *)&blob, sizeof(blob), 0) >= 0
        && BCryptVerifySignature(key, NULL, hash, 32, signature, 64, 0) >= 0;
    if (key)
        BCryptDestroyKey(key);
    if (algorithm)
        BCryptCloseAlgorithmProvider(algorithm, 0);
    return valid;
}

static int read_exact(HINTERNET request, unsigned char *buffer, DWORD size)
{
    while (size) {
        DWORD received = 0;
        if (!WinHttpReadData(request, buffer, size, &received) || !received)
            return 0;
        size -= received;
        buffer += received;
    }
    return 1;
}

static int transfer(const wchar_t *url, uint64_t size, const wchar_t *destination,
                    const unsigned char *expected, int report, const unsigned char *pin,
                    const char *body, DWORD body_size, const struct script_trust *trust)
{
    HINTERNET session = NULL, connection = NULL, request = NULL;
    BCRYPT_ALG_HANDLE algorithm = NULL;
    BCRYPT_HASH_HANDLE hash = NULL;
    HANDLE file = INVALID_HANDLE_VALUE;
    wchar_t target[MAX_PATH] = L"";
    wchar_t host[256], resource[2048];
    unsigned char buffer[65536], checksum[32];
    unsigned char signature[64], nonce[32];
    DWORD status = 0, status_size = sizeof(status);
    int created = 0, success = 0, rejected = 0;

    URL_COMPONENTS components = {0};
    components.dwStructSize = sizeof(components);
    components.dwSchemeLength = (DWORD)-1;
    components.dwHostNameLength = (DWORD)-1;
    components.dwUserNameLength = (DWORD)-1;
    components.dwPasswordLength = (DWORD)-1;
    components.dwUrlPathLength = (DWORD)-1;
    components.dwExtraInfoLength = (DWORD)-1;
    if (!WinHttpCrackUrl(url, 0, 0, &components) ||
        (components.nScheme != INTERNET_SCHEME_HTTP && components.nScheme != INTERNET_SCHEME_HTTPS) ||
        (pin && components.nScheme != INTERNET_SCHEME_HTTPS) ||
        components.dwUserNameLength != 0 || components.dwPasswordLength != 0 ||
        components.dwHostNameLength == 0 || components.dwHostNameLength >= ARRAYSIZE(host) ||
        components.dwUrlPathLength == 0 || components.dwUrlPathLength >= ARRAYSIZE(resource) ||
        components.dwExtraInfoLength != 0)
        return 1;

    wmemcpy(host, components.lpszHostName, components.dwHostNameLength);
    host[components.dwHostNameLength] = 0;
    wmemcpy(resource, components.lpszUrlPath, components.dwUrlPathLength);
    resource[components.dwUrlPathLength] = 0;

    session = WinHttpOpen(L"PXE Tools WinPE", WINHTTP_ACCESS_TYPE_NO_PROXY, NULL, NULL, 0);
    if (!session || !WinHttpSetTimeouts(session, 10000, 10000, 15000, 60000))
        goto finish;
    connection = WinHttpConnect(session, host, components.nPort, 0);
    if (!connection)
        goto finish;
    const wchar_t *method = report ? L"POST" : (destination ? L"GET" : L"HEAD");
    request = WinHttpOpenRequest(connection, method, resource,
                                  NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES,
                                  components.nScheme == INTERNET_SCHEME_HTTPS ? WINHTTP_FLAG_SECURE : 0);
    DWORD redirects = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    if (!request || !WinHttpSetOption(request, WINHTTP_OPTION_REDIRECT_POLICY, &redirects, sizeof(redirects)))
        goto finish;
    if (pin) {
        /* The instance can use a self-signed certificate or one named for its console DNS. */
        DWORD flags = SECURITY_FLAG_IGNORE_UNKNOWN_CA | SECURITY_FLAG_IGNORE_CERT_CN_INVALID;
        if (!WinHttpSetOption(request, WINHTTP_OPTION_SECURITY_FLAGS, &flags, sizeof(flags)))
            goto finish;
    }
    if (!WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0,
                            body ? (LPVOID)body : WINHTTP_NO_REQUEST_DATA, body_size, body_size, 0) ||
        !WinHttpReceiveResponse(request, NULL) ||
        (pin && !matches_certificate(request, pin)) ||
        !WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                             NULL, &status, &status_size, WINHTTP_NO_HEADER_INDEX) ||
        status != (report ? 204 : HTTP_STATUS_OK))
        goto finish;
    if (report) {
        success = 1;
        goto finish;
    }
    wchar_t length[32];
    DWORD length_size = sizeof(length);
    uint64_t announced;
    if (!WinHttpQueryHeaders(request, WINHTTP_QUERY_CONTENT_LENGTH, NULL, length, &length_size,
                             WINHTTP_NO_HEADER_INDEX) || !parse_size(length, &announced))
        goto finish;
    if (trust) {
        const uint64_t envelope = sizeof(signature) + sizeof(nonce);
        if (announced <= envelope || announced > 16384 + envelope) {
            rejected = 1;
            goto finish;
        }
        if (!read_exact(request, signature, sizeof(signature))
            || !read_exact(request, nonce, sizeof(nonce)))
            goto finish;
        if (memcmp(nonce, trust->nonce, sizeof(nonce)) != 0) {
            rejected = 1;
            goto finish;
        }
        size = announced - envelope;
    } else {
        if ((pin || size == 0) ? announced > 16384 : announced != size)
            goto finish;
        size = announced;
    }
    if (!destination) {
        success = 1;
        goto finish;
    }

    if (wcslen(destination) + 5 >= ARRAYSIZE(target))
        goto finish;
    swprintf(target, ARRAYSIZE(target), L"%ls.part", destination);
    file = CreateFileW(target, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE)
        goto finish;
    created = 1;
    if ((expected || trust) && (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, NULL, 0) < 0 ||
        BCryptCreateHash(algorithm, &hash, NULL, 0, NULL, 0, 0) < 0))
        goto finish;
    if (trust && BCryptHashData(hash, nonce, sizeof(nonce), 0) < 0)
        goto finish;

    uint64_t received = 0;
    while (received < size) {
        DWORD chunk = 0, written = 0;
        if (!WinHttpReadData(request, buffer, sizeof(buffer), &chunk) || chunk == 0 ||
            chunk > size - received || (hash && BCryptHashData(hash, buffer, chunk, 0) < 0) ||
            !WriteFile(file, buffer, chunk, &written, NULL) || written != chunk)
            goto finish;
        received += chunk;
    }
    DWORD extra = 0;
    if (!WinHttpReadData(request, buffer, 1, &extra) || extra ||
        ((expected || trust) && BCryptFinishHash(hash, checksum, sizeof(checksum), 0) < 0) ||
        (expected && memcmp(checksum, expected, sizeof(checksum)) != 0))
        goto finish;
    if (trust && !script_signature_valid(trust, checksum, signature)) {
        rejected = 1;
        goto finish;
    }
    if (!FlushFileBuffers(file))
        goto finish;
    BOOL closed = CloseHandle(file);
    file = INVALID_HANDLE_VALUE;
    if (!closed)
        goto finish;
    if (!MoveFileExW(target, destination, MOVEFILE_WRITE_THROUGH))
        goto finish;
    created = 0;
    success = 1;

finish:
    if (pin || trust)
        SecureZeroMemory(buffer, sizeof(buffer));
    if (file != INVALID_HANDLE_VALUE)
        CloseHandle(file);
    if (created)
        DeleteFileW(target);
    if (hash)
        BCryptDestroyHash(hash);
    if (algorithm)
        BCryptCloseAlgorithmProvider(algorithm, 0);
    if (request)
        WinHttpCloseHandle(request);
    if (connection)
        WinHttpCloseHandle(connection);
    if (session)
        WinHttpCloseHandle(session);
    return success ? 0 : rejected ? 2 : 1;
}

/* The DHCP lease can arrive after WinPE has declared the network ready. */
static int fetch(const wchar_t *url, const wchar_t *destination, const struct script_trust *trust)
{
    for (unsigned int attempt = 0; attempt < 12; ++attempt) {
        int result = transfer(url, 0, destination, NULL, 0, NULL, NULL, 0, trust);
        if (result != 1)
            return result;
        Sleep(5000);
    }
    return 1;
}

static int report_first_boot(const wchar_t *url)
{
    HKEY winpe;
    LSTATUS status = RegOpenKeyExW(HKEY_LOCAL_MACHINE,
                                  L"SYSTEM\\CurrentControlSet\\Control\\MiniNT",
                                  0, KEY_QUERY_VALUE, &winpe);
    if (status == ERROR_SUCCESS)
        RegCloseKey(winpe);
    if (status != ERROR_FILE_NOT_FOUND)
        return 1;
    for (unsigned int attempt = 0; attempt < 12; ++attempt) {
        if (transfer(url, 0, NULL, NULL, 1, NULL, NULL, 0, NULL) == 0)
            return 0;
        Sleep(5000);
    }
    return 1;
}

static int report_ready(const wchar_t *url, const wchar_t *pin_text, const wchar_t *path)
{
    unsigned char pin[32];
    char body[1024], probe;
    DWORD size = 0, extra = 0;
    if (!parse_hex(pin_text, pin, sizeof(pin)))
        return 1;
    HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING,
                              FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE)
        return 1;
    BOOL complete = ReadFile(file, body, sizeof(body), &size, NULL)
        && ReadFile(file, &probe, 1, &extra, NULL) && extra == 0;
    CloseHandle(file);
    if (!complete || size == 0)
        return 1;
    return transfer(url, 0, NULL, NULL, 1, pin, body, size, NULL);
}

int wmain(int argc, wchar_t **argv)
{
    if (argc == 4 && wcscmp(argv[1], L"locate") == 0) {
        uint64_t minimum;
        return parse_size(argv[3], &minimum) ? locate_disk(argv[2], minimum) : 1;
    }
    if (argc == 4 && wcscmp(argv[1], L"sole") == 0) {
        uint64_t expected, minimum;
        return parse_digits(argv[2], 18, &expected) && parse_size(argv[3], &minimum)
                   ? locate_sole_disk(expected, minimum)
                   : 1;
    }
    if (argc == 4 && wcscmp(argv[1], L"volume") == 0 && wcslen(argv[2]) == 1) {
        unsigned int number = 0;
        if (argv[3][0] == 0 || wcslen(argv[3]) > 3)
            return 1;
        for (const wchar_t *digit = argv[3]; *digit; ++digit) {
            if (*digit < L'0' || *digit > L'9')
                return 1;
            number = number * 10 + (unsigned int)(*digit - L'0');
        }
        return number < 256 ? volume_on_disk(argv[2][0], number) : 1;
    }
    if (argc == 3 && wcscmp(argv[1], L"report") == 0)
        return transfer(argv[2], 0, NULL, NULL, 1, NULL, NULL, 0, NULL);
    if (argc == 4 && wcscmp(argv[1], L"fetch") == 0)
        return fetch(argv[2], argv[3], NULL);
    if (argc == 6 && wcscmp(argv[1], L"fetch-script") == 0) {
        struct script_trust trust;
        if (!parse_hex(argv[3], trust.coordinates, sizeof(trust.coordinates))
            || !parse_hex(argv[4], trust.nonce, sizeof(trust.nonce)))
            return 1;
        return fetch(argv[2], argv[5], &trust);
    }
    if (argc == 3 && wcscmp(argv[1], L"first-boot") == 0)
        return report_first_boot(argv[2]);
    if (argc == 5 && wcscmp(argv[1], L"ready") == 0)
        return report_ready(argv[2], argv[3], argv[4]);
    if (argc == 3 && wcscmp(argv[1], L"protect-answer") == 0)
        return protect_answer(argv[2]);
    if (argc == 5 && wcscmp(argv[1], L"answer") == 0) {
        unsigned char pin[32];
        if (!parse_hex(argv[3], pin, sizeof(pin)))
            return 1;
        return transfer(argv[2], 0, argv[4], NULL, 0, pin, NULL, 0, NULL);
    }
    if ((argc == 4 && wcscmp(argv[1], L"probe") == 0) ||
        (argc == 6 && wcscmp(argv[1], L"download") == 0)) {
        uint64_t size;
        unsigned char digest[32];
        if (!parse_size(argv[3], &size) || (argc == 6 && !parse_hex(argv[5], digest, sizeof(digest))))
            return 1;
        return transfer(argv[2], size, argc == 6 ? argv[4] : NULL, argc == 6 ? digest : NULL, 0, NULL,
                        NULL, 0, NULL);
    }
    return 2;
}
