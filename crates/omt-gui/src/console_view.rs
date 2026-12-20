//! Read-only console inventory. Each lit pixel marks indexed chunks, not terrain.
use crate::{
    Message, Page,
    style::{self, Btn},
};
use iced::widget::{button, column, container, image, row, scrollable, text};
use iced::{Alignment, Element, Length};
use omt_world::console::Inventory;

#[derive(Debug)]
pub struct Preview {
    pub info: Inventory,
    pub snbt: Option<String>,
    maps: Vec<(String, image::Handle)>,
}

impl Preview {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let info = omt_world::console::inspect(path).map_err(|e| e.to_string())?;
        let snbt = info
            .level
            .as_ref()
            .map(|n| omt_nbt::snbt::to_snbt_pretty(&n.tag));
        let mut maps = Vec::new();
        for (&dim, chunks) in &info.chunks {
            if chunks.is_empty() {
                continue;
            }
            let (mut x0, mut z0, mut x1, mut z1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            for &(x, z) in chunks {
                x0 = x0.min(x);
                z0 = z0.min(z);
                x1 = x1.max(x);
                z1 = z1.max(z);
            }
            let span = i64::from(x1)
                .abs_diff(i64::from(x0))
                .max(i64::from(z1).abs_diff(i64::from(z0)))
                + 1;
            let step = span.div_ceil(384);
            let mut pixels = vec![0; 384 * 384 * 4];
            let color: [u8;4] = match dim {
                1 => [238, 104, 65, 255],
                2 => [202, 148, 253, 255],
                _ => [113, 196, 93, 255],
            };
            for &(x, z) in chunks {
                let u = i64::from(x).abs_diff(i64::from(x0)) / step;
                let v = i64::from(z).abs_diff(i64::from(z0)) / step;
                let i = (v * 384 + u) as usize * 4;
                let mut tile = color;
                if (u + v) % 2 == 1 {
                    for c in &mut tile[..3] { *c = c.saturating_sub(22); }
                }
                pixels[i..i + 4].copy_from_slice(&tile);
            }
            let w = (i64::from(x1).abs_diff(i64::from(x0)) / step + 1) as usize;
            let h = (i64::from(z1).abs_diff(i64::from(z0)) / step + 1) as usize;
            let rgba: Vec<u8> = pixels
                .as_chunks::<{384 * 4}>().0.iter()
                .take(h)
                .flat_map(|line| line[..w * 4].iter().copied())
                .collect();
            let dimension = omt_world::Dimension::from_id(dim).map_or_else(|| format!("Dimension {dim}"), |d| d.name().to_owned());
            let unit = if chunks.len() == 1 { "chunk" } else { "chunks" };
            let scale = if step == 1 { "1 chunk per cell".into() } else { format!("Up to {step} × {step} chunks per cell") };
            maps.push((
                format!("{dimension}   ·   {} {unit}\n\nChunk X   {x0} to {x1}\nChunk Z   {z0} to {z1}\n\n{scale}", chunks.len()),
                image::Handle::from_rgba(w as u32, h as u32, rgba),
            ));
        }
        Ok(Self { info, snbt, maps })
    }

    pub fn view(&self) -> Element<'_, Message> {
        let info = &self.info;
        let mut details=column![
            row![text(info.name()).size(24).width(Length::Fill),
                button("Close").on_press(Message::Nav(Page::Home)).style(style::button_style(Btn::Standard))
            ].align_y(Alignment::Center),
            text(format!("{} Edition   ·   Save version {}   ·   Read only",info.edition,info.version)).size(15),
            text(format!("Indexed chunks   {}     ·     Files   {}",info.count(),info.files)).size(13),
            text("The map shows chunk coverage. World editing and conversion are unavailable for this format.").size(12).color(style::muted()),
        ].spacing(10);
        if let Some(seed) = info.seed() {
            details = details.push(text(format!("Seed {seed}")).size(14));
        }
        for note in &info.notes {
            details = details.push(text(note).size(13));
        }
        for (label, handle) in &self.maps {
            details = details.push(
                container(
                    row![
                        image(handle.clone())
                            .filter_method(image::FilterMethod::Nearest)
                            .width(Length::FillPortion(2))
                            .height(220),
                        text(label).size(14).width(Length::FillPortion(3))
                    ]
                    .align_y(Alignment::Center)
                    .spacing(16),
                )
                .padding(14)
                .max_width(720)
                .style(style::card()),
            );
        }
        if self.snbt.is_some() {
            details = details.push(
                button("Copy level.dat as SNBT")
                    .on_press(Message::CopyConsole)
                    .style(style::button_style(Btn::Standard)),
            );
        }
        scrollable(details.padding(24).width(Length::Fill))
            .height(Length::Fill)
            .into()
    }
}
