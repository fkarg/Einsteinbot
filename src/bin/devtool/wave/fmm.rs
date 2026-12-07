//! Optional native FMM3D 2.1.0 backend for replay. The explicitly subdivided
//! entry point is necessary here because default source-only subdivision
//! leaves these small planet maps in a single direct-summation box.
use einsteinbot::map::{PlanetMap, Vec2};
use std::ffi::{CStr, CString, c_void};

// FMM3D's Fortran ABI passes scalar arguments by pointer and uses INTEGER*8.
type Solve = unsafe extern "C" fn(
    *const i64,
    *const f64,
    *const i64,
    *const [f64; 3],
    *const i64,
    *const f64,
    *const i64,
    *const f64,
    *mut i64,
    *const i64,
    *mut f64,
    *mut f64,
    *mut f64,
    *const i64,
    *const [f64; 3],
    *const i64,
    *mut f64,
    *mut [f64; 3],
    *mut f64,
    *const i64,
    *const i64,
    *const i64,
    *mut f64,
    *mut i64,
);

pub(super) struct Fmm {
    handle: *mut c_void,
    solve: Solve,
    pub leaf_size: i64,
    pub epsilon: f64,
}

// SAFETY: the owned loader handle may be moved between threads. Fmm remains
// !Sync, and the live experiment moves it into one worker for all native calls.
unsafe impl Send for Fmm {}

impl Fmm {
    pub fn load(path: &str, leaf_size: i64, epsilon: f64) -> Result<Self, String> {
        let path = CString::new(path).map_err(|e| e.to_string())?;
        // SAFETY: path is a NUL-terminated library name. The experiment only
        // accepts a user-supplied native build of the documented FMM3D ABI.
        unsafe {
            let handle = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if handle.is_null() {
                let error = libc::dlerror();
                return Err(if error.is_null() {
                    "could not load FMM3D library".to_owned()
                } else {
                    CStr::from_ptr(error).to_string_lossy().into_owned()
                });
            }
            let symbol = libc::dlsym(handle, c"lfmm3d_ndiv_".as_ptr());
            if symbol.is_null() {
                libc::dlclose(handle);
                return Err(
                    "FMM3D library lacks lfmm3d_ndiv_; build the shared library from source".into(),
                );
            }
            Ok(Self {
                handle,
                solve: std::mem::transmute::<*mut c_void, Solve>(symbol),
                leaf_size,
                epsilon,
            })
        }
    }

    pub fn field(&self, map: &PlanetMap) -> Field<'_> {
        Field {
            fmm: self,
            sources: map.planets.iter().map(|p| [p.x, p.y, 0.0]).collect(),
            charges: map
                .planets
                .iter()
                .map(|p| p.mass * (4.0 * std::f64::consts::PI))
                .collect(),
            potential: Vec::new(),
            gradient: Vec::new(),
        }
    }
}

impl Drop for Fmm {
    fn drop(&mut self) {
        // SAFETY: this handle is owned by Fmm, and Field borrows it.
        unsafe { libc::dlclose(self.handle) };
    }
}

pub(super) struct Field<'a> {
    fmm: &'a Fmm,
    sources: Vec<[f64; 3]>,
    charges: Vec<f64>,
    potential: Vec<f64>,
    gradient: Vec<[f64; 3]>,
}

impl Field<'_> {
    pub fn evaluate(
        &mut self,
        targets: &[[f64; 3]],
        include_near: bool,
    ) -> Result<&[[f64; 3]], String> {
        self.gradient.clear();
        self.gradient.resize(targets.len(), [0.0; 3]);
        if targets.is_empty() || self.sources.is_empty() {
            return Ok(&self.gradient);
        }
        self.potential.resize(targets.len(), 0.0);
        let mut periodic = 0;
        let mut error = 0;
        let mut timing = [0.0; 6];
        // SAFETY: coordinates and gradients are contiguous triples. The disabled
        // source outputs, dipoles and target Hessians use separate placeholders.
        // FMM3D's input flags select one charge density and target gradients only.
        unsafe {
            (self.fmm.solve)(
                &1,
                &self.fmm.epsilon,
                &(self.sources.len() as i64),
                self.sources.as_ptr(),
                &1,
                self.charges.as_ptr(),
                &0,
                &0.0,
                &mut periodic,
                &0,
                &mut 0.0,
                &mut 0.0,
                &mut 0.0,
                &(targets.len() as i64),
                targets.as_ptr(),
                &2,
                self.potential.as_mut_ptr(),
                self.gradient.as_mut_ptr(),
                &mut 0.0,
                &self.fmm.leaf_size,
                &2,
                &i64::from(include_near),
                timing.as_mut_ptr(),
                &mut error,
            );
        }
        if error != 0 || !self.gradient.iter().flatten().all(|v| v.is_finite()) {
            return Err(format!(
                "FMM3D failed for {} targets (ier={error})",
                targets.len()
            ));
        }
        Ok(&self.gradient)
    }

    /// Check real far interactions and the signed, scaled inverse-square force
    /// on a distributed synthetic batch before trusting the native backend.
    pub fn verify(fmm: &Fmm) -> Result<(), String> {
        use einsteinbot::protocol::Planet;
        let map = PlanetMap {
            planets: (0..24)
                .map(|i| Planet {
                    x: f64::from(i % 6) * 90.0,
                    y: f64::from(i / 6) * 130.0,
                    radius: 3.0,
                    mass: 100.0 + f64::from(i),
                })
                .collect(),
        };
        let targets: Vec<_> = (0..576)
            .map(|i| {
                [
                    13.0 + f64::from(i % 24) * 21.0,
                    17.0 + f64::from(i / 24) * 22.0,
                    0.0,
                ]
            })
            .collect();
        let mut field = fmm.field(&map);
        let full = field.evaluate(&targets, true)?.to_vec();
        let far = field.evaluate(&targets, false)?;
        let mut sum_far = 0.0;
        let mut sum_field = 0.0;
        let mut sum_error = 0.0;
        for ((&[x, y, _], calculated), far) in targets.iter().zip(full).zip(far) {
            let expected = map
                .acceleration(Vec2::new(x, y))
                .map_err(|e| e.to_string())?;
            sum_field += expected.x.powi(2) + expected.y.powi(2);
            sum_error +=
                (expected.x - calculated[0]).powi(2) + (expected.y - calculated[1]).powi(2);
            sum_far += far[0].powi(2) + far[1].powi(2);
        }
        let relative_error = (sum_error / sum_field).sqrt();
        let far_fraction = (sum_far / sum_field).sqrt();
        if relative_error > 10.0 * fmm.epsilon || far_fraction < 1e-4 {
            return Err(format!(
                "FMM3D validation failed: relative error {relative_error:.3e}, far-only force ratio {far_fraction:.3e}"
            ));
        }
        eprintln!(
            "FMM3D validation: relative RMS force error {relative_error:.3e}, far-only force ratio {far_fraction:.3e}"
        );
        Ok(())
    }
}
