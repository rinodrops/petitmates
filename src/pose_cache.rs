//! Bounded caches for immutable sprite sets. Eviction only drops the cache's
//! reference, never the pixels still in a panel or a compositor snapshot.
use std::{borrow::Cow, cell::RefCell, collections::VecDeque, io::Cursor, rc::Rc};

use crate::coat::Coat;

pub const DISPLAY_BYTES: usize = 16 << 20;
// Repeated steps already have display-sized entries. Retain enough full-size
// poses for picking, recoloring and the most recent change of view.
const NATIVE_BYTES: usize = 12 << 20;

pub struct Cache<K, V> {
    entries: VecDeque<(K, V, usize)>,
    pub bytes: usize,
    limit: usize,
}

impl<K: PartialEq, V: Clone> Cache<K, V> {
    pub fn new(limit: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            limit,
        }
    }

    pub fn get(&mut self, key: &K) -> Option<V> {
        let i = self.entries.iter().position(|(k, _, _)| k == key)?;
        let entry = self.entries.remove(i)?;
        let value = entry.1.clone();
        self.entries.push_front(entry);
        Some(value)
    }

    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        if bytes > self.limit {
            return;
        }
        if let Some(i) = self.entries.iter().position(|(k, _, _)| k == &key) {
            self.bytes -= self.entries.remove(i).unwrap().2;
        }
        while self.bytes + bytes > self.limit {
            self.bytes -= self.entries.pop_back().unwrap().2;
        }
        self.entries.push_front((key, value, bytes));
        self.bytes += bytes;
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

impl<K: PartialEq, V: Clone> Default for Cache<K, V> {
    fn default() -> Self {
        Self::new(DISPLAY_BYTES)
    }
}

/// A customized set lives only while at least one matching pet exists.
pub struct Variants<T>(RefCell<Vec<(Coat, f64, std::rc::Weak<T>)>>);

impl<T> Default for Variants<T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<T> Variants<T> {
    pub fn get(
        &self,
        base: &Rc<T>,
        width: f64,
        coat: Coat,
        load: impl FnOnce() -> Option<T>,
    ) -> Rc<T> {
        let mut variants = self.0.borrow_mut();
        variants.retain(|(_, _, v)| v.strong_count() != 0);
        for (color, size, assets) in variants.iter() {
            if *color == coat && *size == width {
                if let Some(hit) = assets.upgrade() {
                    return hit;
                }
            }
        }
        let Some(assets) = load().map(Rc::new) else {
            return base.clone();
        };
        variants.push((coat, width, Rc::downgrade(&assets)));
        assets
    }
}

/// Keep the compressed version we measured. A replacement on disk cannot
/// silently mix new pixels with the previous manifest's attachment points.
#[derive(PartialEq)]
pub struct Png {
    pub size: (u32, u32),
    checksum: u32,
    bytes: Cow<'static, [u8]>,
}

type NativeKey = (Rc<Png>, Option<Coat>, String);
thread_local! {
    // Share compressed files between sizes and colors too. The registry
    // never extends a source's lifetime, even when a pack is replaced.
    static SOURCES: RefCell<Vec<std::rc::Weak<Png>>> = const { RefCell::new(Vec::new()) };
    static NATIVE: RefCell<Cache<NativeKey, Rc<image::RgbaImage>>> =
        RefCell::new(Cache::new(NATIVE_BYTES));
}

impl Png {
    pub fn read(bytes: impl Into<Cow<'static, [u8]>>) -> Option<Rc<Self>> {
        let bytes = bytes.into();
        let size = image::ImageReader::with_format(Cursor::new(&*bytes), image::ImageFormat::Png)
            .into_dimensions()
            .ok()?;
        if size.0 == 0 || size.1 == 0 || u64::from(size.0) * u64::from(size.1) > 16 << 20 {
            return None;
        }
        let source = Self {
            size,
            checksum: crc32fast::hash(&bytes),
            bytes,
        };
        Some(SOURCES.with_borrow_mut(|sources| {
            sources.retain(|entry| entry.strong_count() > 0);
            if let Some(existing) = sources
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .find(|png| **png == source)
            {
                return existing;
            }
            let png = Rc::new(source);
            sources.push(Rc::downgrade(&png));
            png
        }))
    }

    pub fn pixels(self: &Rc<Self>, name: &str, coat: Option<Coat>) -> Option<Rc<image::RgbaImage>> {
        let coat = coat.filter(|c| !c.is_original());
        let key = (self.clone(), coat, name.into());
        if let Some(hit) = NATIVE.with_borrow_mut(|cache| cache.get(&key)) {
            return Some(hit);
        }
        let image = if let Some(coat) = coat {
            let mut tinted = (*self.pixels(name, None)?).clone();
            crate::coat_mask::tint_builtin(&mut tinted, &self.bytes, name, coat);
            tinted
        } else {
            image::load_from_memory_with_format(&self.bytes, image::ImageFormat::Png)
                .ok()?
                .into_rgba8()
        };
        let image = Rc::new(image);
        NATIVE.with_borrow_mut(|cache| cache.insert(key, image.clone(), image.len()));
        Some(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn least_recently_used_pixels_can_outlive_the_cache() {
        let mut cache = Cache::new(8);
        let held = Rc::new(4);
        cache.insert(1, held.clone(), 4);
        cache.insert(2, Rc::new(5), 4);
        assert_eq!(cache.get(&1), Some(held.clone()));
        cache.insert(3, Rc::new(6), 4);
        assert!(cache.get(&2).is_none());
        cache.insert(4, Rc::new(7), 8);
        assert!(cache.get(&1).is_none());
        assert_eq!(*held, 4);
        cache.insert(5, Rc::new(8), 9);
        assert_eq!((cache.bytes, cache.len()), (8, 1));
    }

    #[test]
    fn metadata_is_cold_and_only_identical_sources_and_colors_share_pixels() {
        NATIVE.with_borrow_mut(|c| *c = Cache::new(NATIVE_BYTES));
        let png = include_bytes!("../assets/bearded_dragon/sprite/s-stand.png");
        let a = Png::read(&png[..]).unwrap();
        let b = Png::read(png.to_vec()).unwrap();
        assert!(Rc::ptr_eq(&a, &b));
        let c = Png::read(&include_bytes!("../assets/pond_turtle/sprite/s-stand.png")[..]).unwrap();
        assert_eq!(NATIVE.with_borrow(|cache| cache.bytes), 0);
        let original = a.pixels("s-stand", None).unwrap();
        let coat = Some(Coat::Dragon { hue: 120. });
        let green = b.pixels("s-stand", coat).unwrap();
        assert!(!Rc::ptr_eq(&original, &green));
        assert!(Rc::ptr_eq(&green, &a.pixels("s-stand", coat).unwrap()));
        assert!(Rc::ptr_eq(&original, &b.pixels("s-stand", None).unwrap()));
        assert!(!Rc::ptr_eq(&original, &c.pixels("s-stand", None).unwrap()));
        assert_eq!(NATIVE.with_borrow(|cache| cache.len()), 3);
        assert!(Png::read(vec![0; 24]).is_none());
    }
}
