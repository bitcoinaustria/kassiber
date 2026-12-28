//! Emit both word sizes of each pipeline for inspection without a GPU.
//! Naga's own validation alone cannot catch invalid Vulkan layout decorations.
use naga::{
    back::{hlsl, msl, pipeline_constants::process_overrides, spv, PipelineConstants},
    valid::{Capabilities, ValidationFlags, Validator},
    AddressSpace,
    ShaderStage::Compute,
    StorageAccess,
};
use std::{fs, path::PathBuf};

mod shaders;

fn main() {
    let out = PathBuf::from(std::env::args_os().nth(1).expect("new output directory"));
    fs::create_dir(&out).unwrap();
    for (bits, wide) in [(32, false), (64, true)] {
        for (name, body, compact) in [
            ("instruction", shaders::INSTRUCTION, None),
            ("register-tiles", shaders::REGISTERS, Some(true)),
            ("register-dense", shaders::REGISTERS, Some(false)),
            ("ram", shaders::RAM, None),
            ("commit", shaders::COMMIT, None),
        ] {
            let file = out.join(format!("{bits}-{name}"));
            let source = shaders::source(wide, body);
            let module = naga::front::wgsl::parse_str(&source).unwrap();
            let mut capabilities = Capabilities::all();
            capabilities.set(Capabilities::SHADER_INT64, wide);
            let info = Validator::new(ValidationFlags::all(), capabilities)
                .validate(&module)
                .unwrap();
            let mut constants = PipelineConstants::default();
            if let Some(compact) = compact {
                constants.insert("compact".into(), f64::from(compact));
            }
            let (module, info) =
                process_overrides(&module, &info, Some((Compute, "main")), &constants).unwrap();

            // These shaders use one group of storage buffers and uniforms.
            // Assign actual slots on every backend. Missing slots must fail
            // instead of producing placeholder resource declarations.
            let mut vk = spv::Options {
                lang_version: (1, 3),
                fake_missing_bindings: false,
                ..Default::default()
            };
            let mut dx = hlsl::Options {
                shader_model: hlsl::ShaderModel::V6_2,
                fake_missing_bindings: false,
                ..Default::default()
            };
            let mut metal = msl::EntryPointResources {
                sizes_buffer: Some(8),
                ..Default::default()
            };
            for (_, variable) in module.global_variables.iter() {
                let Some(key) = variable.binding else {
                    continue;
                };
                assert!(key.group == 0 && key.binding < 8);
                vk.binding_map.insert(
                    key,
                    spv::BindingInfo {
                        descriptor_set: key.group,
                        binding: key.binding,
                        binding_array_size: None,
                    },
                );
                dx.binding_map.insert(
                    key,
                    hlsl::BindTarget {
                        register: key.binding,
                        ..Default::default()
                    },
                );
                metal.resources.insert(
                    key,
                    msl::BindTarget {
                        buffer: Some(key.binding as u8),
                        mutable: matches!(variable.space, AddressSpace::Storage { access }
                        if access.contains(StorageAccess::STORE)),
                        ..Default::default()
                    },
                );
            }
            let entry = Some((Compute, "main".to_owned()));
            let words = spv::write_vec(
                &module,
                &info,
                &vk,
                Some(&spv::PipelineOptions {
                    shader_stage: Compute,
                    entry_point: "main".into(),
                }),
            )
            .unwrap();
            let bytes = words
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>();
            fs::write(file.with_extension("spv"), bytes).unwrap();

            let mut hlsl = String::new();
            let pipeline = hlsl::PipelineOptions {
                entry_point: entry.clone(),
            };
            let dx_info = hlsl::Writer::new(&mut hlsl, &dx, &pipeline)
                .write(&module, &info, None)
                .unwrap();
            assert_eq!(dx_info.entry_point_names[0].as_ref().unwrap(), "main");
            fs::write(file.with_extension("hlsl"), hlsl).unwrap();

            let options = msl::Options {
                lang_version: (2, 4),
                per_entry_point_map: [("main".into(), metal)].into(),
                fake_missing_bindings: false,
                ..Default::default()
            };
            let pipeline = msl::PipelineOptions {
                entry_point: entry,
                ..Default::default()
            };
            let (msl, metal_info) = msl::write_string(&module, &info, &options, &pipeline).unwrap();
            metal_info.entry_point_names[0].as_ref().unwrap();
            fs::write(file.with_extension("metal"), msl).unwrap();
        }
    }
}
