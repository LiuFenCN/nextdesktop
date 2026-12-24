# NextDesktop 媒体格式选型（封面 / 壁纸）

## 列表封面（缩略图）

| 维度 | 推荐 | 说明 |
|------|------|------|
| 容器 | **JPEG**（本项目默认） | 兼容 WebView/asset 协议最好 |
| 质量 | q ≈ 70–75 | 目视足够，体积小 |
| 宽度 | **192px**（可调 160–256） | 网格缩略图够用 |
| 比例 | **16:9 居中裁切** | 与桌面壁纸一致 |
| 备选 | WebP q≈75 | 体积再小 20–40%，但 Windows/WebView 组合偶发异常，列表仍用 JPEG 更稳 |

**缓存**：`nextdesktop-thumbs/<hash>.jpg`，源文件更新后自动重建。

## 壁纸图库（源文件）

| 格式 | 评价 | 建议 |
|------|------|------|
| **WebP** | 体积小、质量好 | 图库优先转 WebP（q 80–90） |
| **AVIF** | 压缩最好 | 新图可用；部分环境解码慢 |
| JPEG | 兼容最好 | 继续可用，体积偏大 |
| PNG | 无损、大 | 仅截图/透明素材 |
| GIF | 动画兼容差 | 避免作壁纸 |

## 视频壁纸

| 格式 | 评价 | 建议 |
|------|------|------|
| **H.264 + MP4** | 兼容最好（Win/Linux/Android） | **首选发布格式** |
| **H.265/HEVC + MP4** | 同质量更小 | 新设备优先；老设备可能黑屏 |
| **AV1 + WebM** | 压缩最佳 | 带宽/存储敏感时用；解码耗电 |
| VP9 + WebM | 较好 | Linux/Chrome 友好 |
| ProRes/未压缩 | 质量高、巨大 | 仅编辑中转 |

**推荐参数（壁纸向）**

- 分辨率：与屏一致或 1080p/1440p 即可  
- 帧率：**24–30 fps**（省电）  
- 码率：H.264 1080p 约 **4–8 Mbps**；H.265/AV1 可再低 30–40%  
- 音轨：可无；有也建议静音播放  

**封面**：有 ffmpeg 时自动抽第一帧 → JPEG 192px。

## 与本项目的衔接

1. 扫描目录时为图片生成 JPEG 封面；视频尝试 ffmpeg 抽帧  
2. 列表优先读 `item.thumb`，失败再回退 `convertFileSrc(item.path)`  
3. 应用壁纸时仍用**原图/原视频路径**（系统壁纸 / WebView 解码）  

## 转换示例

```bash
# 图片 → WebP（库内）
magick input.jpg -quality 88 output.webp

# 视频 → H.264 壁纸
ffmpeg -i in.mov -c:v libx264 -crf 23 -preset medium -vf "scale=1920:-2" -an out.mp4

# 视频 → AV1（体积优先）
ffmpeg -i in.mp4 -c:v libsvtav1 -crf 35 -preset 6 -an out_av1.mkv
```
