# 奶娃正、侧、背三视图

| 视角 | 文件 |
| --- | --- |
| 正视 | [front.png](front.png) |
| 左侧视，朝画面左侧 | [left.png](left.png) |
| 背视 | [back.png](back.png) |

以[仓库参考图](../naiwa-reference.png)为输入，由 Codex 内置 ImageGen 在同一张图上生成三个视角，再拆成 724 × 724 像素的独立 PNG，保留统一比例和脚底基线。使用低 A 姿势，正面与背面的手臂轮廓和腹部分开，供 M3 三维重建使用。

## 生成提示词

> Use case: stylized-concept. Create a production orthographic character turnaround for 3D reconstruction, wide landscape canvas. Image 1 is the reference for the user's desk mascot Naiwa. Exactly three full-body views of the same character in a single row, in equal-width thirds left to right: true straight-on front, true left profile facing image-left with camera rotated precisely 90 degrees around its vertical axis, straight-on rear at 180 degrees. Each is at identical scale, crown height and foot baseline with generous gutters, enough margin in every cell to take three individual rectangular crops. Pose identical between angles: neutral symmetrical low A-pose, shoulders relaxed, arms extended diagonally downward about 45 degrees from the torso, visible clear background gap between each hand and the belly; fingers separated, each hand four digits including thumb. Preserve the original simple golden mustard yellow pear-shaped body, heavy lower belly, smooth domed head continuous with back, small short blunt snout with a narrow neutral mouth seam, two round pale moss-green iris eyes with black pupils on opposite sides, one cream oval belly patch only on the front, dark olive-brown tips on hands and three broad webbed toes, short tapering legs, no tail, hair, ears, nose dot, clothes, accessories, or additions. In the profile the far-side limbs are naturally occluded by the near-side limbs, with the belly bulge and profile of the mouth accurately visible; the rear shows clean uninterrupted golden back and no visible eyes or belly. Soft matte clay material, broad diffuse neutral fill, consistent neutral colors, no harsh shadows or outline. Pure white uniform backdrop, no floor horizon, no ground or cast shadows, no lettering, borders, labels, grids or watermarks. Strict orthographic level camera for all three angles, no perspective foreshortening or viewpoint from above.
