"""最小 PE 解析：段表、.pdata 函数边界、长度前缀字符串池。

不依赖 pefile/ghidra。只做本项目需要的四件事：
1. RVA -> 文件偏移
2. 枚举所有函数边界（.pdata）
3. 枚举所有 jmp [rip+disp] 导入跳板
4. 从任意 RVA 解码长度前缀字符串
"""
import struct

NT_SIG = b"PE\0\0"

class PE:
    def __init__(self, path):
        self.data = open(path, "rb").read()
        self.sections = []
        self._parse_headers()

    def u16(self, off): return struct.unpack_from("<H", self.data, off)[0]
    def u32(self, off): return struct.unpack_from("<I", self.data, off)[0]
    def i32(self, off): return struct.unpack_from("<i", self.data, off)[0]

    def _parse_headers(self):
        d = self.data
        pe_off = self.u32(0x3C)
        assert d[pe_off:pe_off+4] == NT_SIG, "not a PE"
        coff = pe_off + 4
        self.machine = self.u16(coff)
        nsec = self.u16(coff + 2)
        opt_size = self.u16(coff + 16)
        opt = coff + 20
        magic = self.u16(opt)
        self.is64 = magic == 0x20B
        self.image_base = struct.unpack_from("<Q", d, opt + 24)[0] if self.is64 else self.u32(opt + 28)
        self.size_of_headers = self.u32(opt + 60)
        ndirs_off = opt + (108 if self.is64 else 92)
        self.ndirs = self.u32(ndirs_off)
        dirs = []
        base = ndirs_off + 4
        for i in range(self.ndirs):
            rva = self.u32(base + i*8)
            size = self.u32(base + i*8 + 4)
            dirs.append((rva, size))
        self.dirs = dirs
        sec = opt + opt_size
        for i in range(nsec):
            o = sec + i*40
            name = d[o:o+8].rstrip(b"\0").decode("ascii", "replace")
            vsize = self.u32(o+8)
            vaddr = self.u32(o+12)
            rsize = self.u32(o+16)
            raddr = self.u32(o+20)
            self.sections.append(dict(name=name, vsize=vsize, vaddr=vaddr,
                                     rsize=rsize, raddr=raddr))

    def section_of(self, rva):
        for s in self.sections:
            if s["vaddr"] <= rva < s["vaddr"] + max(s["vsize"], s["rsize"]):
                return s
        return None

    def rva_to_off(self, rva):
        s = self.section_of(rva)
        if not s: return None
        delta = rva - s["vaddr"]
        if delta >= s["rsize"]: return None
        return s["raddr"] + delta

    def read(self, rva, n):
        off = self.rva_to_off(rva)
        if off is None or off + n > len(self.data): return None
        return self.data[off:off+n]

    # ---- .pdata
    def functions(self):
        """[(begin_rva, end_rva, unwind_rva)]"""
        if len(self.dirs) <= 3: return []
        rva, size = self.dirs[3]
        if rva == 0: return []
        out = []
        off = self.rva_to_off(rva)
        n = size // 12
        for i in range(n):
            b, e, u = struct.unpack_from("<III", self.data, off + i*12)
            if b == 0 and e == 0: continue
            out.append((b, e, u))
        return out

    # ---- imports
    def imports(self):
        """[(iat_rva, dll, name)]"""
        if len(self.dirs) <= 1 or self.dirs[1][0] == 0: return []
        rva, _ = self.dirs[1]
        out = []
        off = self.rva_to_off(rva)
        idx = 0
        ptr_size = 8 if self.is64 else 4
        while True:
            o = off + idx*20
            if o + 20 > len(self.data): break
            oft, ts, fc, name_rva, ft = struct.unpack_from("<IIIII", self.data, o)
            if name_rva == 0 and ft == 0: break
            dll = self.read_cstr_rva(name_rva) or "?"
            thunk_rva = oft or ft
            t = self.rva_to_off(thunk_rva)
            slot = 0
            while t is not None:
                v = struct.unpack_from("<Q" if self.is64 else "<I", self.data, t + slot*ptr_size)[0]
                if v == 0: break
                ordinal_flag = (1 << 63) if self.is64 else (1 << 31)
                if v & ordinal_flag:
                    name = f"ord_{v & 0xFFFF}"
                else:
                    name = self.read_cstr_rva((v & 0x7FFFFFFF) + 2) or "?"
                out.append((ft + slot*ptr_size, dll, name))
                slot += 1
            idx += 1
        return out

    def read_cstr_rva(self, rva):
        off = self.rva_to_off(rva)
        if off is None: return None
        end = self.data.find(b"\0", off)
        if end < 0: return None
        return self.data[off:end].decode("utf-8", "replace")
