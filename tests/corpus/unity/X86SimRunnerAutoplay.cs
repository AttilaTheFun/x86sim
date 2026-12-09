// x86Sim corpus (tests/corpus/unity/unity-prep.sh --add puts it into Unity's Endless Runner sample): the game plays by
// itself. Start screen -> loadout -> a run with random lane changes, jumps and slides -> game over -> another run or
// the loadout, again and again. Each run loads the character and theme through Addressables and releases them after.
using UnityEngine;
using UnityEngine.SceneManagement;

public class X86SimRunnerAutoplay : MonoBehaviour
{
    float next;
    int runs;
    string last;

    [RuntimeInitializeOnLoadMethod(RuntimeInitializeLoadType.AfterSceneLoad)]
    static void Start0()
    {
        var go = new GameObject("X86SimRunnerAutoplay");
        DontDestroyOnLoad(go);
        go.AddComponent<X86SimRunnerAutoplay>();
    }

    void Update()
    {
        if (Time.unscaledTime < next)
            return;
        next = Time.unscaledTime + 0.5f;
        if (PlayerData.instance != null && !PlayerData.instance.tutorialDone)
        {
            PlayerData.instance.tutorialDone = true;
            PlayerData.instance.Save();
        }
        if (GameManager.instance == null)
        {
            var start = FindAnyObjectByType<StartButton>();
            if (start != null && Time.unscaledTime > 3)
            {
                start.StartGame();
                next = Time.unscaledTime + 3;
            }
            return;
        }
        var state = GameManager.instance.topState;
        var name = state != null ? state.GetName() : "none";
        if (name != last)
            Debug.Log("x86sim autoplay: " + name + " at " + Time.unscaledTime.ToString("F1") + " s, run " + runs);
        last = name;
        if (state is LoadoutState loadout)
        {
            // as a player: Run once the button is enabled (the character and theme databases are loaded)
            if (loadout.runButton == null || !loadout.runButton.interactable)
                return;
            loadout.StartGame();
            next = Time.unscaledTime + 4;
        }
        else if (state is GameState game)
        {
            if (game.gameOverPopup != null && game.gameOverPopup.activeSelf)
            {
                game.GameOver();
                next = Time.unscaledTime + 3;
                return;
            }
            var tm = TrackManager.instance;
            if (tm == null || !tm.isMoving || tm.characterController == null)
                return;
            switch (Random.Range(0, 4))
            {
                case 0: tm.characterController.ChangeLane(-1); break;
                case 1: tm.characterController.ChangeLane(1); break;
                case 2: tm.characterController.Jump(); break;
                default: tm.characterController.Slide(); break;
            }
            next = Time.unscaledTime + Random.Range(0.3f, 0.9f);
        }
        else if (state is GameOverState over)
        {
            if (++runs % 2 == 0)
                over.GoToLoadout();
            else
                over.RunAgain();
            next = Time.unscaledTime + 4;
        }
    }
}
