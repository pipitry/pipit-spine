use anyhow::{Context, Result, bail};

/// 二进制读取游标。
pub(super) struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    pub(super) strings: Vec<Option<String>>,
}

impl<'a> Reader<'a> {
    pub(super) fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            strings: Vec::new(),
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).context("偏移溢出")?;
        if end > self.buf.len() {
            bail!(
                "二进制数据在偏移 {} 处提前结束（需要 {} 字节）",
                self.pos,
                n
            );
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub(super) fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
    }

    pub(super) fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn sbyte(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }

    pub(super) fn boolean(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    /// 大端 f32。
    pub(super) fn float(&mut self) -> Result<f32> {
        let b: [u8; 4] = self.take(4)?.try_into().unwrap();
        Ok(f32::from_be_bytes(b))
    }

    /// 大端 i32（非变长），用于颜色等定长字段。
    pub(super) fn int32(&mut self) -> Result<i32> {
        let b: [u8; 4] = self.take(4)?.try_into().unwrap();
        Ok(i32::from_be_bytes(b))
    }

    /// 跳过文件头的 8 字节 hash。
    pub(super) fn skip_hash(&mut self) -> Result<()> {
        self.skip(8)
    }

    /// 当前读取位置，仅用于诊断信息。
    pub(super) fn pos(&self) -> usize {
        self.pos
    }

    /// Spine 的变长整数。`positive` 为 false 时按 zigzag 解码。
    pub(super) fn varint(&mut self, positive: bool) -> Result<i32> {
        let mut b = self.u8()?;
        let mut result = (b & 0x7F) as i32;
        if b & 0x80 != 0 {
            b = self.u8()?;
            result |= ((b & 0x7F) as i32) << 7;
            if b & 0x80 != 0 {
                b = self.u8()?;
                result |= ((b & 0x7F) as i32) << 14;
                if b & 0x80 != 0 {
                    b = self.u8()?;
                    result |= ((b & 0x7F) as i32) << 21;
                    if b & 0x80 != 0 {
                        result |= ((self.u8()? & 0x7F) as i32) << 28;
                    }
                }
            }
        }
        Ok(if positive {
            result
        } else {
            ((result as u32) >> 1) as i32 ^ -(result & 1)
        })
    }

    pub(super) fn int(&mut self) -> Result<i32> {
        self.varint(true)
    }

    pub(super) fn string(&mut self) -> Result<Option<String>> {
        let byte_count = self.varint(true)?;
        match byte_count {
            0 => Ok(None),
            1 => Ok(Some(String::new())),
            n => {
                let bytes = self.take((n - 1) as usize)?;
                Ok(Some(String::from_utf8_lossy(bytes).into_owned()))
            }
        }
    }

    /// 字符串表引用，1 基。
    pub(super) fn string_ref(&mut self) -> Result<Option<String>> {
        let index = self.varint(true)?;
        if index == 0 {
            return Ok(None);
        }
        self.strings
            .get((index - 1) as usize)
            .cloned()
            .with_context(|| {
                format!(
                    "字符串表引用越界: {index}（表长 {}，读取位置 {}）",
                    self.strings.len(),
                    self.pos
                )
            })
    }
}
