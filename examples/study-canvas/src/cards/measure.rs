use super::*;
/// Shapes newly written text at canvas scale so a merge or excerpt can lay out before it renders.
pub struct StudyCardMeasurer {
    text: Rc<WindowTextSystem>,
    font: Font,
}

impl StudyCardMeasurer {
    pub fn new(window: &Window) -> Self {
        Self {
            text: window.text_system().clone(),
            font: window.text_style().font(),
        }
    }

    pub fn measure(&self, node: &Node<StudyCard>, style: ResolvedNodeTheme) -> CanvasSize {
        let root = node.branch_parent.is_none()
            && node.container.is_none()
            && node.branch_summary.is_none();
        self.measure_at_depth(node, style, root)
    }

    pub fn measure_excerpt(&self, node: &Node<StudyCard>, style: ResolvedNodeTheme) -> CanvasSize {
        // The uncommitted card has no parent yet. Use the branch typography of its ghost slot.
        self.measure_at_depth(node, style, false)
    }

    fn measure_at_depth(
        &self,
        node: &Node<StudyCard>,
        style: ResolvedNodeTheme,
        root: bool,
    ) -> CanvasSize {
        let card = &node.data;
        let size = node.sizing.resolve(None, CanvasSize::new(272., 74.));
        let (pad_x, pad_y, title_px, border, weight) = if style.shape == NodeShape::Card {
            if root {
                (16., 12., 14.5, 1.25, style.font_weight)
            } else {
                (12., 9., 12.5, 1., 600)
            }
        } else {
            (
                style.padding_x_px,
                style.padding_y_px,
                style.font_size_px,
                style.border_width_px,
                style.font_weight,
            )
        };
        let content_width = (size.width - 2. * (pad_x + border)).max(1.);
        let line_height = title_px * 1.28;
        let badge_width = card.tags.first().map_or(0., |badge| {
            self.text_size(badge, FontWeight::MEDIUM, 9.5, 13., None)
                .width
                + 21.
        });
        let header = self.text_size(
            &card.title,
            FontWeight(f32::from(weight)),
            title_px,
            line_height,
            Some((content_width - badge_width).max(60.0)),
        );
        let mut height = 2.0 * (pad_y + border)
            + header
                .height
                .max(if badge_width > 0. { 17. } else { line_height });
        if !card.excerpt.is_empty() {
            height += 5.0
                + self
                    .text_size(
                        &card.excerpt,
                        FontWeight::NORMAL,
                        11.0,
                        15.5,
                        Some(content_width),
                    )
                    .height;
        }
        if !card.note.is_empty() {
            height += 5.0
                + self
                    .text_size(
                        &card.note,
                        FontWeight::NORMAL,
                        10.5,
                        14.5,
                        Some(content_width),
                    )
                    .height;
        }
        // Wrap each source independently, including merged cards with several pages.
        let mut row_width = 0.;
        for label in card
            .sources
            .iter()
            .map(|s| &s.citation)
            .chain(card.tags.iter().skip(1))
        {
            let width = self
                .text_size(label, FontWeight::MEDIUM, 9.5, 13., None)
                .width
                + 10.;
            if row_width == 0. || row_width + width > content_width {
                height += 21.;
                row_width = 0.;
            }
            row_width += width + 5.;
        }
        node.sizing
            .resolve(Some(CanvasSize::new(size.width, height.ceil())), size)
    }

    fn text_size(
        &self,
        text: &str,
        weight: FontWeight,
        font_px: f32,
        line_px: f32,
        width: Option<f32>,
    ) -> CanvasSize {
        let mut font = self.font.clone();
        font.weight = weight;
        let run = TextRun {
            len: text.len(),
            font,
            ..TextRun::default()
        };
        let lines = self.text.shape_text(
            text.to_owned().into(),
            px(font_px),
            &[run],
            width.map(|width| px(width.max(1.0))),
            None,
        );
        let mut size = CanvasSize::default();
        if let Ok(lines) = lines {
            for line in lines {
                let bounds = line.size(px(line_px));
                size.width = size.width.max(bounds.width.into());
                size.height += f32::from(bounds.height);
            }
        }
        size
    }
}
