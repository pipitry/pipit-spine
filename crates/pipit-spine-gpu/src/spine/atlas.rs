//! Spine `.atlas` 文本格式解析。
//!
//! 支持 Region GPU 渲染所需的图集字段：页尺寸 + region 的 `bounds` / `rotate` / `offsets` /
//! `orig` / `index`。旧的 `xy`+`size` 写法仍然支持，因为解析成本极低。
//!
//! 结构识别方式与 spine-csharp `Atlas.cs` 一致——**用「行内是否含冒号」区分属性行与名称
//! 行**，而不是缩进。Spine 4.x 导出的紧凑图集里页属性与 region 属性都是顶格的，靠缩进
//! 判断会全盘错位。
//!
//! 坐标系说明：Spine atlas 的 `bounds` 以图像**左上角**为原点、y 向下，与 PNG 行序一致。
//! wgpu 纹理的 v=0 同样位于首行，所以这里**不做** spine-csharp `Atlas.FlipV()` 那样的翻转，
//! UV 直接由像素坐标除以页尺寸得到。

use anyhow::{Context, Result, bail};
use std::collections::HashMap;

/// 图集页（一张 PNG）。
#[derive(Debug, Clone)]
pub struct AtlasPage {
    pub name: String,
    pub width: i32,
    pub height: i32,
}

/// 图集内的一个区域。
#[derive(Debug, Clone)]
pub struct AtlasRegion {
    pub name: String,
    pub page: usize,
    /// 在页内左上角的像素坐标。
    pub x: i32,
    pub y: i32,
    /// 在页内占用的像素尺寸（已含 90° 旋转的打包方向）。
    pub width: i32,
    pub height: i32,
    /// 图集里的 `rotate: 90`，表示该区域顺时针旋转存放。
    pub rotated: bool,
    /// 未打包回原图时的尺寸，用于还原被裁掉的透明边。
    pub original_width: i32,
    pub original_height: i32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub index: i32,
}

impl AtlasRegion {
    /// 返回 `(u, v, u2, v2)`，即未旋转时的纹理包围盒。
    ///
    /// 旋转区域用 `height`/`width` 交换展开，与 spine-csharp `Atlas.cs` 的 `degrees == 90`
    /// 分支一致。
    pub fn uv_bounds(&self, page: &AtlasPage) -> (f32, f32, f32, f32) {
        let w = page.width as f32;
        let h = page.height as f32;
        let u = self.x as f32 / w;
        let v = self.y as f32 / h;
        let (u2, v2) = if self.rotated {
            (
                (self.x + self.height) as f32 / w,
                (self.y + self.width) as f32 / h,
            )
        } else {
            (
                (self.x + self.width) as f32 / w,
                (self.y + self.height) as f32 / h,
            )
        };
        (u, v, u2, v2)
    }
}

/// 一份完整的图集描述。
#[derive(Debug, Clone, Default)]
pub struct Atlas {
    pub pages: Vec<AtlasPage>,
    /// 按名称索引；同名 region 保留首次出现的那个（与 Spine 的 `FindRegion` 行为一致）。
    index: HashMap<String, usize>,
    pub regions: Vec<AtlasRegion>,
}

impl Atlas {
    pub fn region(&self, name: &str) -> Option<&AtlasRegion> {
        self.index.get(name).map(|&i| &self.regions[i])
    }

    pub fn page(&self, region: &AtlasRegion) -> &AtlasPage {
        &self.pages[region.page]
    }
}

/// 解析图集文本。
pub fn parse(text: &str) -> Result<Atlas> {
    let lines: Vec<&str> = text.lines().collect();
    let mut atlas = Atlas::default();
    let mut i = 0;

    // 跳过文件起始的空行。
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    if i >= lines.len() {
        bail!("图集文件为空");
    }

    // `None` 表示「期待一个页名」，`Some(idx)` 表示「期待一个 region 名」。
    let mut current_page: Option<usize> = None;

    while i < lines.len() {
        let raw = lines[i];

        // 空行把解析器重置回「期待页名」状态。
        if raw.trim().is_empty() {
            current_page = None;
            i += 1;
            continue;
        }

        match current_page {
            None => {
                let name = raw.trim().to_string();
                atlas.pages.push(AtlasPage {
                    name,
                    width: 0,
                    height: 0,
                });
                let page_index = atlas.pages.len() - 1;
                current_page = Some(page_index);
                i += 1;

                while i < lines.len() {
                    let Some((key, values)) = parse_entry(lines[i]) else {
                        break;
                    };
                    apply_page_field(&mut atlas.pages[page_index], key, &values)?;
                    i += 1;
                }
            }
            Some(page_index) => {
                let mut region = AtlasRegion {
                    name: raw.trim().to_string(),
                    page: page_index,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    rotated: false,
                    original_width: 0,
                    original_height: 0,
                    offset_x: 0,
                    offset_y: 0,
                    index: 0,
                };
                i += 1;

                while i < lines.len() {
                    let Some((key, values)) = parse_entry(lines[i]) else {
                        break;
                    };
                    apply_region_field(&mut region, key, &values)?;
                    i += 1;
                }
                push_region(&mut atlas, region);
            }
        }
    }

    if atlas.pages.is_empty() {
        bail!("图集文件没有解析出任何页");
    }
    for page in &atlas.pages {
        if page.width <= 0 || page.height <= 0 {
            bail!("图集页 {} 缺少有效的 size", page.name);
        }
    }
    Ok(atlas)
}

fn push_region(atlas: &mut Atlas, mut region: AtlasRegion) {
    // 未显式给出 orig 时按打包尺寸推断，等价于「没有被裁边」。
    if region.original_width == 0 && region.original_height == 0 {
        region.original_width = region.width;
        region.original_height = region.height;
    }
    let idx = atlas.regions.len();
    atlas.regions.push(region);
    let name = atlas.regions[idx].name.clone();
    atlas.index.entry(name).or_insert(idx);
}

/// 拆分 `key: v0, v1, ...`。名称行（不含冒号）返回 `None`。
fn parse_entry(line: &str) -> Option<(&str, Vec<&str>)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (key, rest) = trimmed.split_once(':')?;
    let values = rest.split(',').map(|s| s.trim()).collect();
    Some((key.trim(), values))
}

fn apply_page_field(page: &mut AtlasPage, key: &str, values: &[&str]) -> Result<()> {
    match key {
        // `size: 4096,4096`
        "size" => {
            page.width = int(values, 0)?;
            page.height = int(values, 1)?;
        }
        "pma" if values.first() == Some(&"true") => {
            bail!("当前 Region 材质需要 straight-alpha 图集，不支持 pma:true")
        }
        // format / filter / repeat 由宿主的图像加载设置控制。
        _ => {}
    }
    Ok(())
}

fn apply_region_field(region: &mut AtlasRegion, key: &str, values: &[&str]) -> Result<()> {
    match key {
        "bounds" => {
            region.x = int(values, 0)?;
            region.y = int(values, 1)?;
            region.width = int(values, 2)?;
            region.height = int(values, 3)?;
        }
        // 旧式写法：xy + size。
        "xy" => {
            region.x = int(values, 0)?;
            region.y = int(values, 1)?;
        }
        "size" => {
            region.width = int(values, 0)?;
            region.height = int(values, 1)?;
        }
        "orig" => {
            region.original_width = int(values, 0)?;
            region.original_height = int(values, 1)?;
        }
        "offsets" => {
            region.offset_x = int(values, 0)?;
            region.offset_y = int(values, 1)?;
            if values.len() >= 4 {
                region.original_width = int(values, 2)?;
                region.original_height = int(values, 3)?;
            }
        }
        "rotate" => {
            // `rotate: 90` / `rotate: true` 都表示顺时针旋转存放。
            region.rotated = match values.first().copied().unwrap_or("false") {
                "true" => true,
                "false" => false,
                other => other.parse::<i32>().unwrap_or(0) != 0,
            };
        }
        "index" => region.index = int(values, 0)?,
        _ => {}
    }
    Ok(())
}

fn int(values: &[&str], i: usize) -> Result<i32> {
    let raw = values
        .get(i)
        .with_context(|| format!("缺少第 {i} 个数值"))?;
    raw.parse::<i32>()
        .with_context(|| format!("无法解析整数 {raw:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 与源资产一致的顶格紧凑格式。
    const SAMPLE: &str = "\
图集.png
size:4096,4096
filter:Linear,Linear
下巴
bounds:703,1902,467,306
内手
bounds:2342,2181,251,325
rotate:90
";

    #[test]
    fn parses_compact_top_level_format() {
        let atlas = parse(SAMPLE).unwrap();
        assert_eq!(atlas.pages.len(), 1);
        assert_eq!(atlas.pages[0].width, 4096);
        assert_eq!(atlas.pages[0].height, 4096);
        assert_eq!(atlas.regions.len(), 2);

        let chin = atlas.region("下巴").unwrap();
        assert_eq!(
            (chin.x, chin.y, chin.width, chin.height),
            (703, 1902, 467, 306)
        );
        assert!(!chin.rotated);
        assert_eq!((chin.original_width, chin.original_height), (467, 306));
    }

    #[test]
    fn rotated_region_swaps_uv_extent() {
        let atlas = parse(SAMPLE).unwrap();
        let hand = atlas.region("内手").unwrap();
        assert!(hand.rotated);
        let (u, v, u2, v2) = hand.uv_bounds(&atlas.pages[0]);
        assert!((u - 2342.0 / 4096.0).abs() < 1e-6);
        assert!((v - 2181.0 / 4096.0).abs() < 1e-6);
        assert!((u2 - (2342.0 + 325.0) / 4096.0).abs() < 1e-6);
        assert!((v2 - (2181.0 + 251.0) / 4096.0).abs() < 1e-6);
    }

    #[test]
    fn at_most_one_page_per_region_run() {
        // `size` 出现在 region 段内时归 region，而不是覆盖页尺寸。
        let text = "p.png\nsize:64,64\nr\nbounds:0,0,8,8\nsize:8,8\n";
        let atlas = parse(text).unwrap();
        assert_eq!(atlas.pages[0].width, 64);
        assert_eq!(atlas.regions[0].width, 8);
    }
}
