// x86Sim corpus (tests/corpus/unity/unity-prep.sh puts it into a Unity game): managed garbage as a busy game with
// many SDK threads makes it, so the IL2CPP GC stops the world every few seconds: the main thread allocates each frame,
// and 64 background threads allocate a little and sleep.
using System.Collections.Generic;
using System.Threading;
using UnityEngine;

public class X86SimChurn : MonoBehaviour
{
    const int Threads = 64;
    readonly List<object> keep = new List<object>();
    int frame;

    [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.AfterSceneLoad)]
    static void Start0()
    {
        var go = new GameObject("X86SimChurn");
        DontDestroyOnLoad(go);
        go.AddComponent<X86SimChurn>();
        for (int t = 0; t < Threads; t++)
        {
            int id = t;
            new Thread(() => Work(id)) { IsBackground = true, Name = "churn " + id }.Start();
        }
    }

    static void Work(int id)
    {
        var mine = new List<object>();
        for (long n = 0; ; n++)
        {
            for (int i = 0; i < 20; i++)
                mine.Add(new byte[128 + ((i + id) & 511)]);
            mine.Add(string.Concat("t", id.ToString(), " ", n.ToString()));
            if (mine.Count > 4000)
                mine.RemoveRange(0, 2000);
            Thread.Sleep(50);
        }
    }

    void Update()
    {
        frame++;
        for (int i = 0; i < 500; i++)
            keep.Add(new byte[64 + (i & 255)]);
        keep.Add(string.Format("frame {0} at {1:F2}", frame, Time.time));
        if (keep.Count > 20000)
            keep.RemoveRange(0, 10000);
    }
}
