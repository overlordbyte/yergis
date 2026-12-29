//! `PostGIS` qaytargan ikki o'lchamli, little-endian WKB'ni o'qish.

#[derive(Debug, Default, PartialEq)]
pub struct Shapes {
    pub points: Vec<[f64; 2]>,
    pub lines: Vec<Vec<[f64; 2]>>,
    /// Har bir poligon – tashqi halqa va teshiklari.
    pub polygons: Vec<Vec<Vec<[f64; 2]>>>,
}

/// Buzuq ma'lumotda `None`.
pub fn parse(bytes: &[u8]) -> Option<Shapes> {
    let mut shapes = Shapes::default();
    Reader(bytes).geometry(&mut shapes)?;
    Some(shapes)
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, tail) = self.0.split_first_chunk::<N>()?;
        self.0 = tail;
        Some(*head)
    }

    fn count(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn point(&mut self) -> Option<[f64; 2]> {
        Some([f64::from_le_bytes(self.take()?), f64::from_le_bytes(self.take()?)])
    }

    fn points(&mut self) -> Option<Vec<[f64; 2]>> {
        (0..self.count()?).map(|_| self.point()).collect()
    }

    fn geometry(&mut self, shapes: &mut Shapes) -> Option<()> {
        let [1] = self.take()? else { return None };
        match self.count()? {
            // Bo'sh nuqta NaN koordinatalar bilan yoziladi.
            1 => shapes.points.extend(Some(self.point()?).filter(|[x, y]| x.is_finite() && y.is_finite())),
            2 => {
                let line = self.points()?;
                shapes.lines.push(line);
            }
            3 => {
                let rings = (0..self.count()?).map(|_| self.points()).collect::<Option<_>>()?;
                shapes.polygons.push(rings);
            }
            4..=7 => {
                for _ in 0..self.count()? {
                    self.geometry(shapes)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collections_are_flattened_and_truncation_is_safe() {
        let mut bytes = vec![1, 7, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 0];
        bytes.extend(1.5_f64.to_le_bytes());
        bytes.extend(2.5_f64.to_le_bytes());
        assert_eq!(parse(&bytes), Some(Shapes { points: vec![[1.5, 2.5]], ..Shapes::default() }));
        assert!((0..bytes.len()).all(|length| parse(&bytes[..length]).is_none()));
    }
}
