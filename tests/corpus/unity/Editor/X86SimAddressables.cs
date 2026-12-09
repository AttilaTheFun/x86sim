// x86Sim corpus (tests/corpus/unity/unity-prep.sh --add puts it into Assets/X86Sim/Editor): the Addressables content
// is built before the player (x86Sim's X86SimBuild runs X86SimPreBuild.Run first), as its developers do by hand
// (Window > Asset Management > Addressables > Build) in a project whose settings leave it out of player builds.
// Without it the player has no aa/settings.json and every Addressables load fails.
using UnityEditor.AddressableAssets;
using UnityEditor.AddressableAssets.Settings;
using UnityEngine;

public static class X86SimPreBuild
{
    public static void Run()
    {
        if (AddressableAssetSettingsDefaultObject.Settings == null)
            return;
        AddressableAssetSettings.BuildPlayerContent(out var result);
        if (!string.IsNullOrEmpty(result.Error))
            throw new System.Exception("x86sim: Addressables content build failed: " + result.Error);
        Debug.Log("x86sim: Addressables content built in " + result.Duration.ToString("F1") + " s");
    }
}
