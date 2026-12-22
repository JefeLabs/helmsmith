// The types of `designer.mjs`, for the Vite configs.
export declare const designerPackage: string;
export declare const flowSpecSource: string;
export declare function designerBuild(): string;
export declare function designerAliases(): { find: RegExp; replacement: string }[];
