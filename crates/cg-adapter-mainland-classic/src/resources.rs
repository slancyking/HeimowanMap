use cg_adapter_api::ResourceProfile;

/// Installed files in the mainland 3.0.0 client's GraphicInfo load order.
pub const MAINLAND_CLASSIC_3000_RESOURCES: ResourceProfile = ResourceProfile {
    id: "mainland-classic-3000",
    graphic_info_paths: &[
        "bin/GraphicInfo_20.bin",
        "bin/GraphicInfoEX_4.bin",
        "bin/GraphicInfoV3_18.bin",
        "bin/Puk2/GraphicInfo_PUK2_2.bin",
        "bin/Puk3/Graphicinfo_PUK3_1.bin",
        "bin/GraphicInfo_Joy_22.bin",
        "bin/sec/GraphicInfo_SEC_1.bin",
        "bin/sec/GraphicInfo_SEC2_1.bin",
        "bin/sec/GraphicInfo_SEC3_1.bin",
    ],
};
