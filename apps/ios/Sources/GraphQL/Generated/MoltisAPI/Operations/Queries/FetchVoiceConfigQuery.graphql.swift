// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct FetchVoiceConfigQuery: GraphQLQuery {
    static let operationName: String = "FetchVoiceConfig"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"query FetchVoiceConfig { voice { __typename config { __typename tts { __typename enabled provider } stt { __typename enabled provider } } } voicewake { __typename get { __typename enabled } } }"#
      ))

    public init() {}

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.QueryRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("voice", Voice.self),
        .field("voicewake", Voicewake.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        FetchVoiceConfigQuery.Data.self
      ] }

      /// Voice configuration queries.
      var voice: Voice { __data["voice"] }
      /// Voicewake configuration.
      var voicewake: Voicewake { __data["voicewake"] }

      /// Voice
      ///
      /// Parent Type: `VoiceQuery`
      nonisolated struct Voice: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.VoiceQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("config", Config.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchVoiceConfigQuery.Data.Voice.self
        ] }

        /// Get voice configuration.
        var config: Config { __data["config"] }

        /// Voice.Config
        ///
        /// Parent Type: `VoiceConfig`
        nonisolated struct Config: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.VoiceConfig }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("tts", Tts?.self),
            .field("stt", Stt?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchVoiceConfigQuery.Data.Voice.Config.self
          ] }

          var tts: Tts? { __data["tts"] }
          var stt: Stt? { __data["stt"] }

          /// Voice.Config.Tts
          ///
          /// Parent Type: `VoiceTtsConfig`
          nonisolated struct Tts: MoltisAPI.SelectionSet {
            let __data: DataDict
            init(_dataDict: DataDict) { __data = _dataDict }

            static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.VoiceTtsConfig }
            static var __selections: [ApolloAPI.Selection] { [
              .field("__typename", String.self),
              .field("enabled", Bool?.self),
              .field("provider", String?.self),
            ] }
            static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
              FetchVoiceConfigQuery.Data.Voice.Config.Tts.self
            ] }

            var enabled: Bool? { __data["enabled"] }
            var provider: String? { __data["provider"] }
          }

          /// Voice.Config.Stt
          ///
          /// Parent Type: `VoiceSttConfig`
          nonisolated struct Stt: MoltisAPI.SelectionSet {
            let __data: DataDict
            init(_dataDict: DataDict) { __data = _dataDict }

            static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.VoiceSttConfig }
            static var __selections: [ApolloAPI.Selection] { [
              .field("__typename", String.self),
              .field("enabled", Bool?.self),
              .field("provider", String?.self),
            ] }
            static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
              FetchVoiceConfigQuery.Data.Voice.Config.Stt.self
            ] }

            var enabled: Bool? { __data["enabled"] }
            var provider: String? { __data["provider"] }
          }
        }
      }

      /// Voicewake
      ///
      /// Parent Type: `VoicewakeQuery`
      nonisolated struct Voicewake: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.VoicewakeQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("get", Get.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchVoiceConfigQuery.Data.Voicewake.self
        ] }

        /// Get wake word configuration.
        var get: Get { __data["get"] }

        /// Voicewake.Get
        ///
        /// Parent Type: `VoicewakeConfig`
        nonisolated struct Get: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.VoicewakeConfig }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("enabled", Bool?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchVoiceConfigQuery.Data.Voicewake.Get.self
          ] }

          var enabled: Bool? { __data["enabled"] }
        }
      }
    }
  }

}